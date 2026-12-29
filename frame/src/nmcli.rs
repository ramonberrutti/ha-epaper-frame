//! Wi-Fi on the Pi, through NetworkManager's command.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use crate::store::Store;
use crate::wifi::{Choice, Found, Network};

const DEVICE: &str = "wlan0";
const SETUP: &str = "epaper-frame-setup";
const HOME: &str = "epaper-frame";
/// Also in packaging/pi/epaper-frame-dnsmasq.conf.
const ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 42, 0, 1);
/// The ID of the Wi-Fi that was chosen on the page.
const SAVED: &str = "wifi";

pub struct NetworkManager {
    store: Store,
}

impl NetworkManager {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    fn try_join(&self, id: &str, choice: &Choice) -> io::Result<bool> {
        let hidden = if choice.hidden { "yes" } else { "no" };
        // Not on the SD card until it has worked.
        let mut add = vec![
            "connection",
            "add",
            "save",
            "no",
            "type",
            "wifi",
            "ifname",
            DEVICE,
            "con-name",
            HOME,
            "connection.uuid",
            id,
            "connection.autoconnect",
            "no",
            "ssid",
            &choice.name,
            "802-11-wireless.hidden",
            hidden,
        ];
        if !choice.password.is_empty() {
            add.extend([
                "wifi-sec.key-mgmt",
                "wpa-psk",
                "wifi-sec.psk",
                &choice.password,
            ]);
        }
        nmcli(&add)?;
        // The first try can fail because the radio was running its own network
        // and hasn't seen any other yet.
        for _ in 0..2 {
            if nmcli(&["-w", "45", "connection", "up", "uuid", id]).is_ok() {
                return Ok(true);
            }
            thread::sleep(Duration::from_secs(3));
        }
        Ok(false)
    }
}

impl Network for NetworkManager {
    fn is_online(&self) -> bool {
        nmcli(&["-t", "-f", "TYPE,STATE", "device"]).is_ok_and(|list| {
            list.lines()
                .any(|line| matches!(line, "wifi:connected" | "ethernet:connected"))
        })
    }

    fn has_saved(&self) -> io::Result<bool> {
        let list = nmcli(&["-t", "-f", "TYPE,AUTOCONNECT", "connection"])?;
        Ok(list.lines().any(|line| line == "802-11-wireless:yes"))
    }

    fn scan(&self) -> io::Result<Vec<Found>> {
        let list = nmcli(&[
            "-t",
            "-f",
            "SIGNAL,SECURITY,SSID",
            "device",
            "wifi",
            "list",
            "ifname",
            DEVICE,
            "--rescan",
            "yes",
        ])?;
        Ok(parse_scan(&list))
    }

    fn open(&self, name: &str, password: &str) -> io::Result<SocketAddr> {
        self.close()?;
        let address = format!("{ADDRESS}/24");
        // Never on the SD card, so that a restart always ends it.
        nmcli(&[
            "connection",
            "add",
            "save",
            "no",
            "type",
            "wifi",
            "ifname",
            DEVICE,
            "con-name",
            SETUP,
            "connection.autoconnect",
            "no",
            "ssid",
            name,
            "802-11-wireless.mode",
            "ap",
            "802-11-wireless.band",
            "bg",
            "ipv4.method",
            "shared",
            "ipv4.addresses",
            &address,
            "ipv6.method",
            "disabled",
            "wifi-sec.key-mgmt",
            "wpa-psk",
            "wifi-sec.proto",
            "rsn",
            "wifi-sec.pairwise",
            "ccmp",
            "wifi-sec.group",
            "ccmp",
            "wifi-sec.psk",
            password,
        ])?;
        nmcli(&["-w", "45", "connection", "up", "id", SETUP])?;
        Ok((ADDRESS, 80).into())
    }

    fn close(&self) -> io::Result<()> {
        let list = nmcli(&["-t", "-f", "NAME", "connection"])?;
        for _ in list.lines().filter(|&name| name == SETUP) {
            nmcli(&["connection", "delete", "id", SETUP])?;
        }
        Ok(())
    }

    fn join(&self, choice: &Choice) -> io::Result<bool> {
        self.close()?;
        let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")?;
        let id = id.trim();
        let worked = self.try_join(id, choice);
        if !matches!(worked, Ok(true)) {
            let _ = nmcli(&["connection", "delete", "uuid", id]);
            return worked;
        }
        // Saves it, and prefers it to networks that were set up in other ways.
        nmcli(&[
            "connection",
            "modify",
            "uuid",
            id,
            "connection.autoconnect",
            "yes",
            "connection.autoconnect-priority",
            "999",
        ])?;
        let old = self.store.read(SAVED)?;
        self.store.write(SAVED, id.as_bytes())?;
        if let Some(old) = old {
            // It may have been removed by hand.
            let _ = nmcli(&[
                "connection",
                "delete",
                "uuid",
                &String::from_utf8_lossy(&old),
            ]);
        }
        Ok(true)
    }
}

/// Errors never include the arguments, because one can be a password.
fn nmcli(arguments: &[&str]) -> io::Result<String> {
    let output = Command::new("nmcli")
        .args(arguments)
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(io::Error::other(format!("NetworkManager: {error}")))
}

/// Strongest first, and each name once.
fn parse_scan(list: &str) -> Vec<Found> {
    let mut networks: Vec<(u8, Found)> = list
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ':');
            let signal = parts.next()?.parse().ok()?;
            let security = parts.next()?;
            let name = unescape(parts.next()?);
            // Names that aren't text can't be typed back.
            let usable = !name.trim().is_empty()
                && !name.contains(|c: char| c.is_control() || c == char::REPLACEMENT_CHARACTER)
                // Company networks need more than a password.
                && !security.contains("802.1X");
            let open = security.is_empty();
            usable.then_some((signal, Found { name, open }))
        })
        .collect();
    networks.sort_by_key(|(signal, _)| std::cmp::Reverse(*signal));
    let mut found: Vec<Found> = vec![];
    for (_, network) in networks {
        if found.iter().all(|n| n.name != network.name) {
            found.push(network);
        }
    }
    found
}

/// nmcli puts a backslash before each colon and backslash.
fn unescape(text: &str) -> String {
    let mut letters = text.chars();
    let mut plain = String::new();
    while let Some(letter) = letters.next() {
        match letter {
            '\\' => plain.extend(letters.next()),
            _ => plain.push(letter),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_scan() {
        let list = "40:WPA2:Home\n90:WPA1 WPA2:Home\n70::Cafe\\: free \\\\o\n80:WPA2:\n\
                    60:WPA2 802.1X:Office\n95:WPA2:bad\u{FFFD}\nnonsense\n";
        let network = |name: &str, open| Found {
            name: name.into(),
            open,
        };
        assert_eq!(
            parse_scan(list),
            [network("Home", false), network("Cafe: free \\o", true)]
        );
    }
}
