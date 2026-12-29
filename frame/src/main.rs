//! Command for the Pi: identifies the screen and draws finished pictures.

#[cfg(target_os = "linux")]
mod linux;
mod simulated_wifi;

use std::error::Error;
use std::fs::{self, File};
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use epaper_frame::announce::Announcer;
use epaper_frame::http;
use epaper_frame::nmcli::NetworkManager;
use epaper_frame::picture::{FILE_BYTES, encode, test_pattern};
use epaper_frame::screen::{Draw, Item, Screen};
use epaper_frame::service::{Limits, Service};
use epaper_frame::store::Store;
use epaper_frame::wifi::{self, Network};
use simulated_wifi::SimulatedWifi;

const USAGE: &str = "\
Usage: epaper-frame <command>

  info            Read the panel type
  test-pattern    Draw six colour bars: black, white, yellow, red, blue, green
  draw <file>     Draw a picture file made by scripts/convert.py
  run             Work with Home Assistant
  simulate <dir>  Like run, but save each picture to a folder instead of drawing it

run and simulate read these environment variables:
  STATE_DIRECTORY   Where to save the pairing and the last photo
  PORT              8080 if not set";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["info"] => screen::info(),
        ["test-pattern"] => draw_now(&encode(&test_pattern())),
        ["draw", path] => read_picture(path).and_then(|file| draw_now(&file)),
        ["run"] => run(Box::new(|item| {
            screen::draw(&item.file()).map_err(|e| e.to_string())
        })),
        ["simulate", folder] => {
            let folder = PathBuf::from(folder);
            run(Box::new(move |item| {
                simulate(&folder, item).map_err(|e| e.to_string())
            }))
        }
        ["-h" | "--help"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("epaper-frame: {e}");
            ExitCode::FAILURE
        }
    }
}

fn draw_now(file: &[u8]) -> Result<()> {
    println!("Drawing. This takes about 30 seconds.");
    screen::draw(file)?;
    println!("Done.");
    Ok(())
}

fn read_picture(path: &str) -> Result<Vec<u8>> {
    let mut file = Vec::new();
    // One byte more than a picture is enough to notice a file that is too long.
    File::open(path)
        .map_err(|e| format!("cannot open {path}: {e}"))?
        .take(FILE_BYTES as u64 + 1)
        .read_to_end(&mut file)?;
    Ok(file)
}

fn run(draw: Draw) -> Result<()> {
    let folder = std::env::var_os("STATE_DIRECTORY").ok_or("STATE_DIRECTORY is not set")?;
    let port = match std::env::var("PORT") {
        Ok(port) => port.parse().map_err(|_| "PORT is not a port number")?,
        Err(_) => 8080,
    };
    // Before anything is counted or drawn, so that a second copy of the
    // program stops here. The first address also accepts IPv4.
    let listener = TcpListener::bind(("::", port))
        .or_else(|_| TcpListener::bind(("0.0.0.0", port)))
        .map_err(|e| format!("cannot use port {port}: {e}"))?;

    let boot = boot_id();
    let store = Store::open(folder)?;
    let screen = Screen::start(store.clone(), draw)?;
    let service = Service::new(store.clone(), screen, &boot, limits())
        .map_err(|e| -> Box<dyn Error> { e })?;
    let service = Arc::new(service);
    let server = service.clone();
    thread::spawn(move || http::serve(listener, server));

    if let Some(network) = network(&store)? {
        let service = service.clone();
        thread::spawn(move || {
            if let Err(e) = wifi::check(&*network, &service, &store, &boot, wifi_limits()) {
                eprintln!("Problem with the Wi-Fi: {e}");
            }
        });
    }

    let silent = is_simulated() && std::env::var_os("SIMULATE_SILENT").is_some();
    let announcer = (!silent).then(|| Announcer::new(port)).transpose()?;
    let mut announced = None;
    loop {
        let pairing = service.is_pairing();
        if announced != Some(pairing) {
            if let Some(announcer) = &announcer {
                announcer.announce(&service.id, &service.name, pairing)?;
            }
            announced = Some(pairing);
        }
        thread::sleep(Duration::from_millis(500));
        service.tick();
    }
}

/// Changes each time the Pi starts. Elsewhere, each run counts as a start.
fn boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id").map_or_else(
        |_| format!("{:?}", std::time::SystemTime::now()).replace(' ', ""),
        |id| id.trim().to_owned(),
    )
}

fn is_simulated() -> bool {
    std::env::args().nth(1).as_deref() == Some("simulate")
}

/// The simulator has no Wi-Fi unless a test gives it one.
fn network(store: &Store) -> Result<Option<Box<dyn Network>>> {
    if !is_simulated() {
        return Ok(Some(Box::new(NetworkManager::new(store.clone()))));
    }
    let Some(folder) = std::env::var_os("SIMULATE_WIFI") else {
        return Ok(None);
    };
    let address = std::env::var("SIMULATE_PAGE")?.parse()?;
    Ok(Some(Box::new(SimulatedWifi {
        folder: folder.into(),
        address,
    })))
}

/// A time that a test asked for.
fn seconds(name: &str) -> Option<Duration> {
    let seconds = std::env::var(name).ok()?.parse().ok()?;
    Some(Duration::from_secs_f32(seconds))
}

fn wifi_limits() -> wifi::Limits {
    let mut limits = wifi::Limits::default();
    if is_simulated() {
        limits.wait = seconds("SIMULATE_WIFI_WAIT").unwrap_or(limits.wait);
        limits.setup = seconds("SIMULATE_WIFI_SETUP").unwrap_or(limits.setup);
    }
    limits
}

/// The simulator can shorten the waits, for tests.
fn limits() -> Limits {
    let mut limits = Limits::default();
    if is_simulated() {
        limits.quick_start = seconds("SIMULATE_QUICK_START").unwrap_or(limits.quick_start);
        limits.pairing_mode = seconds("SIMULATE_PAIRING_MODE").unwrap_or(limits.pairing_mode);
        limits.attempt = seconds("SIMULATE_ATTEMPT").unwrap_or(limits.attempt);
    }
    limits
}

/// Stands in for the screen: takes a while, then saves the picture. The file
/// `code` holds the pairing code while it is shown, and `wifi` the name and
/// password of the frame's own network. Creating a file called `fail` makes
/// drawing fail.
fn simulate(folder: &Path, item: &Item) -> Result<()> {
    let seconds = std::env::var("SIMULATE_SECONDS").ok();
    let seconds = seconds.and_then(|s| s.parse().ok()).unwrap_or(20.0);
    thread::sleep(Duration::from_secs_f32(seconds));
    if folder.join("fail").exists() {
        return Err("simulated failure".into());
    }
    let count = fs::read_dir(folder)?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".epf"))
        .count();
    fs::write(folder.join(format!("{count:04}.epf")), item.file())?;
    let (code, wifi) = match item {
        Item::Code { code, .. } => (Some(code.clone()), None),
        Item::WifiSetup { network, password } => (None, Some(format!("{network}\n{password}"))),
        Item::Paired { .. } | Item::Photo(_) => (None, None),
    };
    for (name, text) in [("code", code), ("wifi", wifi)] {
        let path = folder.join(name);
        if let Some(text) = text {
            // In one step, so that a test can't read half of it.
            fs::write(folder.join("new.tmp"), text)?;
            fs::rename(folder.join("new.tmp"), path)?;
        } else if path.exists() {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
use linux as screen;

#[cfg(not(target_os = "linux"))]
mod screen {
    use super::Result;

    pub fn info() -> Result<()> {
        Err("this command only runs on the Raspberry Pi".into())
    }
    pub fn draw(_: &[u8]) -> Result<()> {
        info()
    }
}
