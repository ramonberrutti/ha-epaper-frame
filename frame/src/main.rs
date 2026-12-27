//! Command for the Pi: identifies the screen and draws finished pictures.

#[cfg(target_os = "linux")]
mod linux;

use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::process::ExitCode;

use epaper_frame::picture::{FILE_BYTES, encode, test_pattern};

const USAGE: &str = "\
Usage: epaper-frame <command>

  info            Read the panel type
  test-pattern    Draw six colour bars: black, white, yellow, red, blue, green
  draw <file>     Draw a picture file made by scripts/convert.py";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["info"] => screen::info(),
        ["test-pattern"] => draw_now(&encode(&test_pattern())),
        ["draw", path] => read_picture(path).and_then(|file| draw_now(&file)),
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
