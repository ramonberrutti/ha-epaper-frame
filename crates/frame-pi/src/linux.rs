//! Connects the driver to the Pi's pins and buses.

use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::process::ExitCode;

use embedded_hal::digital::{self, ErrorKind, InputPin, OutputPin};
use frame_core::{HEADER_BYTES, MESSAGE_BYTES, decode, encode, test_pattern};
use frame_pi::e673::E673;
use frame_pi::eeprom::PanelInfo;
use gpiocdev::Request;
use gpiocdev::line::{Bias, Value};
use linux_embedded_hal::spidev::{SpiModeFlags, SpidevOptions};
use linux_embedded_hal::{Delay, I2cdev, SpidevBus};

const GPIO_CHIP: &str = "/dev/gpiochip0";
const I2C_BUS: &str = "/dev/i2c-1";
const SPI_DEVICE: &str = "/dev/spidev0.0";
const SPI_HZ: u32 = 10_000_000;

const CS: u32 = 8;
const BUSY: u32 = 17;
const DC: u32 = 22;
const RESET: u32 = 27;

const USAGE: &str = "\
Usage: frame-pi <command>

  info            Read the panel type
  test-pattern    Draw six colour bars: black, white, yellow, red, blue, green
  draw <file>     Draw a picture file made by frame-convert";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["info"] => read_panel().map(|info| println!("{info}")),
        ["test-pattern"] => draw(&encode(&test_pattern())),
        ["draw", path] => read_picture(path).and_then(|message| draw(&message)),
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

fn read_picture(path: &str) -> Result<Vec<u8>> {
    let mut message = Vec::new();
    // One byte more than a picture is enough to notice a file that is too long.
    File::open(path)
        .map_err(|e| format!("cannot open {path}: {e}"))?
        .take(MESSAGE_BYTES as u64 + 1)
        .read_to_end(&mut message)?;
    Ok(message)
}

fn read_panel() -> Result<PanelInfo> {
    let mut i2c = I2cdev::new(I2C_BUS)
        .map_err(|e| format!("cannot open {I2C_BUS}: {e}. Is I2C switched on?"))?;
    PanelInfo::read(&mut i2c).map_err(|e| format!("cannot read the screen's EEPROM: {e}").into())
}

fn draw(message: &[u8]) -> Result<()> {
    // Check everything before touching the screen.
    decode(message)?;
    let info = read_panel()?;
    if !info.is_supported() {
        return Err(format!("this driver does not support the panel\n{info}").into());
    }

    let mut panel = E673 {
        cs: output(CS, Value::Active)?,
        dc: output(DC, Value::Inactive)?,
        reset: output(RESET, Value::Active)?,
        busy: busy_input()?,
        spi: open_spi()?,
        delay: Delay,
    };
    println!("Drawing. This takes about 30 seconds.");
    panel.draw(&message[HEADER_BYTES..])?;
    println!("Done.");
    Ok(())
}

fn open_spi() -> Result<SpidevBus> {
    let mut spi = SpidevBus::open(SPI_DEVICE)
        .map_err(|e| format!("cannot open {SPI_DEVICE}: {e}. Is SPI switched on?"))?;
    let options = SpidevOptions::new()
        .bits_per_word(8)
        .max_speed_hz(SPI_HZ)
        .mode(SpiModeFlags::SPI_MODE_0)
        .build();
    spi.configure(&options)?;
    Ok(spi)
}

/// One GPIO line, held until dropped so that no other program can use it.
struct Pin {
    request: Request,
    line: u32,
}

fn output(line: u32, initial: Value) -> Result<Pin> {
    let request = Request::builder()
        .on_chip(GPIO_CHIP)
        .with_consumer("frame-pi")
        .with_line(line)
        .as_output(initial)
        .with_bias(Bias::Disabled)
        .request()
        .map_err(|e| pin_error(line, e))?;
    Ok(Pin { request, line })
}

fn busy_input() -> Result<Pin> {
    let request = Request::builder()
        .on_chip(GPIO_CHIP)
        .with_consumer("frame-pi")
        .with_line(BUSY)
        .as_input()
        .with_bias(Bias::PullUp)
        .request()
        .map_err(|e| pin_error(BUSY, e))?;
    Ok(Pin {
        request,
        line: BUSY,
    })
}

fn pin_error(line: u32, e: gpiocdev::Error) -> String {
    format!("cannot use GPIO {line}: {e}. Is another program using the screen?")
}

#[derive(Debug)]
struct PinError;

impl digital::Error for PinError {
    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

impl digital::ErrorType for Pin {
    type Error = PinError;
}

impl OutputPin for Pin {
    fn set_low(&mut self) -> std::result::Result<(), PinError> {
        self.request
            .set_value(self.line, Value::Inactive)
            .map(drop)
            .map_err(|_| PinError)
    }
    fn set_high(&mut self) -> std::result::Result<(), PinError> {
        self.request
            .set_value(self.line, Value::Active)
            .map(drop)
            .map_err(|_| PinError)
    }
}

impl InputPin for Pin {
    fn is_high(&mut self) -> std::result::Result<bool, PinError> {
        self.request
            .value(self.line)
            .map(|v| v == Value::Active)
            .map_err(|_| PinError)
    }
    fn is_low(&mut self) -> std::result::Result<bool, PinError> {
        self.is_high().map(|high| !high)
    }
}
