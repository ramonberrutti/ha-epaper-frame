//! Command for the Pi: identifies the screen and draws finished pictures.

#[cfg(target_os = "linux")]
mod linux;

use std::error::Error;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use frame_core::{MESSAGE_BYTES, encode, test_pattern};
use frame_pi::service::{self, Settings};

const USAGE: &str = "\
Usage: frame-pi <command>

  info            Read the panel type
  test-pattern    Draw six colour bars: black, white, yellow, red, blue, green
  draw <file>     Draw a picture file made by frame-convert
  run             Draw the pictures that arrive over MQTT
  simulate <dir>  Like run, but save each picture to a folder instead

run and simulate read these environment variables:
  MQTT_HOST, MQTT_PORT (1883), MQTT_USERNAME, MQTT_PASSWORD
  STATE_DIRECTORY   Where to remember the last picture drawn";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["info"] => screen::info(),
        ["test-pattern"] => draw_now(&encode(&test_pattern())),
        ["draw", path] => read_picture(path).and_then(|message| draw_now(&message)),
        ["run"] => settings().and_then(|s| service::run(s, screen::draw)),
        ["simulate", folder] => {
            let folder = PathBuf::from(folder);
            settings().and_then(|s| service::run(s, move |message| simulate(&folder, message)))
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
            eprintln!("frame-pi: {e}");
            ExitCode::FAILURE
        }
    }
}

fn draw_now(message: &[u8]) -> Result<()> {
    println!("Drawing. This takes about 30 seconds.");
    screen::draw(message)?;
    println!("Done.");
    Ok(())
}

fn read_picture(path: &str) -> Result<Vec<u8>> {
    let mut message = Vec::new();
    // One byte more than a picture is enough to notice a file that is too long.
    File::open(path)
        .map_err(|e| format!("cannot open {path}: {e}"))?
        .take(MESSAGE_BYTES as u64 + 1)
        .read_to_end(&mut message)?;
    Ok(message)
}

fn settings() -> Result<Settings> {
    let text = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let port = text("MQTT_PORT").unwrap_or_else(|| "1883".into());
    Ok(Settings {
        host: text("MQTT_HOST").ok_or("MQTT_HOST is not set")?,
        port: port.parse().map_err(|_| "MQTT_PORT is not a port number")?,
        login: text("MQTT_USERNAME").map(|u| (u, text("MQTT_PASSWORD").unwrap_or_default())),
        state_folder: text("STATE_DIRECTORY")
            .ok_or("STATE_DIRECTORY is not set")?
            .into(),
    })
}

/// Stands in for the screen: takes a while, then saves the picture. A file
/// called `fail` in the folder makes it fail.
fn simulate(folder: &Path, message: &[u8]) -> Result<()> {
    let seconds = std::env::var("SIMULATE_SECONDS").ok();
    let seconds = seconds.and_then(|s| s.parse().ok()).unwrap_or(20.0);
    std::thread::sleep(Duration::from_secs_f32(seconds));
    if folder.join("fail").exists() {
        return Err("simulated failure".into());
    }
    let count = fs::read_dir(folder)?.count();
    fs::write(folder.join(format!("{count:04}.epf")), message)?;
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
