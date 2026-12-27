//! Turns a photo into a picture file for the frame, plus a PNG preview.

use std::error::Error;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::PathBuf;
use std::process::ExitCode;

use frame_core::convert::{Options, convert};

const USAGE: &str = "\
Usage: frame-convert <photo> [options]

Writes <photo>.epf for the frame and <photo>.preview.png to look at.

  -o, --output <file>     Picture file to write
  -p, --preview <file>    PNG preview to write
  -s, --saturation <n>    0 to 1, default 0.5
      --rotate-180        For a panel mounted upside down
  -h, --help              Show this help";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("frame-convert: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let (mut photo, mut output, mut preview) = (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>);
    let mut options = Options::default();

    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or("an option is missing its value");
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("-o" | "--output") => output = Some(value()?.into()),
            Some("-p" | "--preview") => preview = Some(value()?.into()),
            Some("-s" | "--saturation") => {
                options.saturation = value()?
                    .to_str()
                    .and_then(|s| s.parse().ok())
                    .ok_or("saturation must be a number")?;
            }
            Some("--rotate-180") => options.rotate_180 = true,
            Some(s) if s.starts_with('-') => {
                return Err(format!("unknown option {s}\n\n{USAGE}").into());
            }
            _ if photo.is_none() => photo = Some(arg.into()),
            _ => return Err("only one photo at a time".into()),
        }
    }

    let photo = photo.ok_or(USAGE)?;
    let output = output.unwrap_or_else(|| photo.with_extension("epf"));
    let preview = preview.unwrap_or_else(|| photo.with_extension("preview.png"));
    if output == photo || preview == photo || output == preview {
        return Err("the photo, picture file and preview must be different files".into());
    }

    let picture = convert(BufReader::new(File::open(&photo)?), options)?;
    fs::write(&output, &picture.message)?;
    picture
        .preview
        .save_with_format(&preview, image::ImageFormat::Png)?;
    println!("Wrote {} and {}", output.display(), preview.display());
    Ok(())
}
