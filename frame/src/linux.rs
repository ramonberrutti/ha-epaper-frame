//! Connects the driver to the Pi's pins and buses.

use std::error::Error;

use embedded_hal::digital::{self, ErrorKind, InputPin, OutputPin};
use epaper_frame::e673::E673;
use epaper_frame::eeprom::PanelInfo;
use epaper_frame::picture::decode;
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

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub fn info() -> Result<()> {
    println!("{}", read_panel()?);
    Ok(())
}

fn read_panel() -> Result<PanelInfo> {
    let mut i2c = I2cdev::new(I2C_BUS)
        .map_err(|e| format!("cannot open {I2C_BUS}: {e}. Is I2C switched on?"))?;
    PanelInfo::read(&mut i2c).map_err(|e| format!("cannot read the screen's EEPROM: {e}").into())
}

/// Draws a complete picture file, after checking both it and the panel.
pub fn draw(file: &[u8]) -> Result<()> {
    // Check everything before touching the screen.
    let pixels = decode(file)?;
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
    panel.draw(pixels)?;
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
        .with_consumer("epaper-frame")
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
        .with_consumer("epaper-frame")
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
