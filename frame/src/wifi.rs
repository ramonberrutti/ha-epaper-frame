//! Wi-Fi setup: when the saved Wi-Fi doesn't work after plugging in, the frame
//! opens its own network, where a phone can choose another one.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::{Duration, Instant};

use crate::portal::Portal;
use crate::service::{Result, Service, random};
use crate::store::Store;

/// Which start of the device has already been checked.
const CHECKED: &str = "wifi-checked";
const POLL: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name: String,
    /// Empty for an open network.
    pub password: String,
    /// Typed by hand, so it may be a network that hides its name.
    pub hidden: bool,
}

/// What the device's network software has to do.
pub trait Network: Send {
    fn is_online(&self) -> bool;
    fn has_saved(&self) -> io::Result<bool>;
    fn scan(&self) -> io::Result<Vec<Found>>;
    /// Opens the frame's own network, and says where to serve the page.
    fn open(&self, name: &str, password: &str) -> io::Result<SocketAddr>;
    /// Closes it, and goes back to the saved networks.
    fn close(&self) -> io::Result<()>;
    /// Saves the choice only if it works.
    fn join(&self, choice: &Choice) -> io::Result<bool>;
}

#[derive(Clone, Copy)]
pub struct Limits {
    /// How long the saved Wi-Fi gets after plugging in.
    pub wait: Duration,
    /// How long setup stays open when there is a saved Wi-Fi.
    pub setup: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            wait: Duration::from_secs(5 * 60),
            setup: Duration::from_secs(10 * 60),
        }
    }
}

/// Runs once per start of the device, even if the program restarts.
pub fn check(
    network: &dyn Network,
    service: &Arc<Service>,
    store: &Store,
    boot: &str,
    limits: Limits,
) -> Result<()> {
    // Left open if the program stopped during setup.
    network.close()?;
    let saved = network.has_saved()?;
    if saved && store.read(CHECKED)?.as_deref() == Some(boot.as_bytes()) {
        return Ok(());
    }
    let until = Instant::now() + limits.wait;
    let mut online = network.is_online();
    while saved && !online && Instant::now() < until {
        thread::sleep(POLL.min(limits.wait));
        online = network.is_online();
    }
    store.write(CHECKED, boot.as_bytes())?;
    if online {
        return Ok(());
    }

    let password = format!("{:08}", random()? % 100_000_000);
    let name = service.network_name();
    println!("No Wi-Fi, so opening {name} for setup");
    service.begin_setup(&name, &password);
    let ends = saved.then(|| Instant::now() + limits.setup);
    let result = set_up(network, &name, &password, ends);
    // Whatever happened, never leave the setup screen up for no reason.
    let closed = match result {
        Ok(true) => Ok(()),
        _ => network.close(),
    };
    service.end_setup(matches!(result, Ok(true)))?;
    result?;
    Ok(closed?)
}

/// Returns whether a new Wi-Fi works.
fn set_up(
    network: &dyn Network,
    name: &str,
    password: &str,
    ends: Option<Instant>,
) -> Result<bool> {
    // The radio can't look for networks while it runs its own.
    let mut found = network.scan().unwrap_or_else(|e| {
        eprintln!("Cannot look for networks: {e}");
        vec![]
    });
    found.retain(|n| n.name != name);
    let mut failed = None;
    loop {
        let address = network.open(name, password)?;
        let portal = Portal::open(address, &found, failed.take())?;
        let choice = match ends {
            None => portal.choices.recv().map_err(|e| e.to_string())?,
            Some(ends) => {
                let left = ends.saturating_duration_since(Instant::now());
                match portal.choices.recv_timeout(left) {
                    Ok(choice) => choice,
                    Err(RecvTimeoutError::Timeout) => return Ok(false),
                    Err(e) => return Err(e.to_string().into()),
                }
            }
        };
        // Lets the phone receive the answer before its connection goes away.
        thread::sleep(Duration::from_secs(1));
        drop(portal);
        match network.join(&choice) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) => eprintln!("Cannot join the new Wi-Fi: {e}"),
        }
        failed = Some(choice.name);
    }
}
