//! Driver for the E673 panel: 7.3 inch, 800x480, Spectra 6.
//!
//! Ported from Pimoroni's `inky_e673.py`, commit 54725762.
//! MIT licence, Copyright (c) 2018 Pimoroni Ltd. See LICENSE-PIMORONI.
//!
//! Pimoroni's driver only warns when the panel stays busy too long, and carries
//! on when a refresh never shows as busy. This one returns an error for both.

use core::fmt;

use embedded_hal::delay::DelayNs;
use embedded_hal::digital::{InputPin, OutputPin};
use embedded_hal::spi::SpiBus;

use crate::picture::PIXEL_BYTES;

const PSR: u8 = 0x00;
const PWR: u8 = 0x01;
const POF: u8 = 0x02;
const POFS: u8 = 0x03;
const PON: u8 = 0x04;
const BTST1: u8 = 0x05;
const BTST2: u8 = 0x06;
const BTST3: u8 = 0x08;
const DTM1: u8 = 0x10;
const DRF: u8 = 0x12;
const PLL: u8 = 0x30;
const CDI: u8 = 0x50;
const TCON: u8 = 0x60;
const TRES: u8 = 0x61;
const VDCS: u8 = 0x82;
const PWS: u8 = 0xE3;

/// Linux limits one SPI transfer to 4096 bytes by default.
const CHUNK_BYTES: usize = 4096;
const POLL_MS: u32 = 100;
/// How long to pause when a short step doesn't show as busy.
const SETTLE_MS: u32 = 300;
/// The longest a short step may stay busy.
const STEP_LIMIT_MS: u32 = 5_000;
/// The longest a refresh may take. It normally needs 20 to 35 seconds.
const REFRESH_LIMIT_MS: u32 = 40_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Spi,
    Pin,
    /// The panel stayed busy past the time limit.
    Timeout(&'static str),
    /// The panel never reported a refresh, so it probably didn't happen.
    NoRefresh,
    /// The picture didn't have exactly the right number of bytes.
    PixelCount,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spi => write!(f, "could not send data to the screen"),
            Self::Pin => write!(f, "could not use a screen control pin"),
            Self::Timeout(step) => write!(f, "the screen stayed busy too long during {step}"),
            Self::NoRefresh => write!(f, "the screen did not react to the refresh command"),
            Self::PixelCount => write!(f, "the picture has the wrong number of bytes"),
        }
    }
}

impl core::error::Error for Error {}

pub struct E673<SPI, CS, DC, RESET, BUSY, DELAY> {
    pub spi: SPI,
    pub cs: CS,
    /// Low for a command, high for data.
    pub dc: DC,
    pub reset: RESET,
    /// Low while the panel is busy. Needs a pull-up.
    pub busy: BUSY,
    pub delay: DELAY,
}

impl<SPI, CS, DC, RESET, BUSY, DELAY> E673<SPI, CS, DC, RESET, BUSY, DELAY>
where
    SPI: SpiBus,
    CS: OutputPin,
    DC: OutputPin,
    RESET: OutputPin,
    BUSY: InputPin,
    DELAY: DelayNs,
{
    /// Draws a complete picture of packed pixels.
    pub fn draw(&mut self, pixels: &[u8]) -> Result<(), Error> {
        let mut upload = self.start()?;
        upload.write(pixels)?;
        upload.refresh()
    }

    /// Wakes the panel, ready for pixels to be sent in pieces. The picture on
    /// screen stays until [`Upload::refresh`]; dropping the upload keeps it.
    pub fn start(&mut self) -> Result<Upload<'_, SPI, CS, DC, RESET, BUSY, DELAY>, Error> {
        self.reset.set_low().map_err(|_| Error::Pin)?;
        self.delay.delay_ms(30);
        self.reset.set_high().map_err(|_| Error::Pin)?;
        self.delay.delay_ms(30);
        self.wait_step("reset")?;

        self.send(0xAA, &[0x49, 0x55, 0x20, 0x08, 0x09, 0x18])?;
        self.send(PWR, &[0x3F])?;
        self.send(PSR, &[0x5F, 0x69])?;
        self.send(BTST1, &[0x40, 0x1F, 0x1F, 0x2C])?;
        self.send(BTST3, &[0x6F, 0x1F, 0x1F, 0x22])?;
        self.send(BTST2, &[0x6F, 0x1F, 0x17, 0x17])?;
        self.send(POFS, &[0x00, 0x54, 0x00, 0x44])?;
        self.send(TCON, &[0x02, 0x00])?;
        self.send(PLL, &[0x08])?;
        self.send(CDI, &[0x3F])?; // white border
        self.send(TRES, &[0x03, 0x20, 0x01, 0xE0])?;
        self.send(PWS, &[0x2F])?;
        self.send(VDCS, &[0x01])?;

        let upload = Upload {
            panel: self,
            sent: 0,
        };
        upload.panel.begin(DTM1)?;
        Ok(upload)
    }

    fn refresh(&mut self) -> Result<(), Error> {
        let drawn = self.power_on_and_draw();
        // Always try to switch the high voltage off, even after a failure.
        let off = self.power_off();
        drawn.and(off)
    }

    fn power_on_and_draw(&mut self) -> Result<(), Error> {
        self.send(PON, &[])?;
        self.wait_step("power on")?;
        self.send(BTST2, &[0x6F, 0x1F, 0x17, 0x49])?;
        self.send(DRF, &[0x00])?;
        self.wait_refresh()
    }

    fn power_off(&mut self) -> Result<(), Error> {
        self.send(POF, &[0x00])?;
        self.wait_step("power off")?;
        self.send(PSR, &[0x4F, 0x6E])?;
        self.wait_step("shutdown")
    }

    fn is_busy(&mut self) -> Result<bool, Error> {
        self.busy.is_low().map_err(|_| Error::Pin)
    }

    fn wait_step(&mut self, step: &'static str) -> Result<(), Error> {
        if !self.is_busy()? {
            self.delay.delay_ms(SETTLE_MS);
            return Ok(());
        }
        for _ in 0..STEP_LIMIT_MS / POLL_MS {
            self.delay.delay_ms(POLL_MS);
            if !self.is_busy()? {
                return Ok(());
            }
        }
        Err(Error::Timeout(step))
    }

    fn wait_refresh(&mut self) -> Result<(), Error> {
        let mut started = self.is_busy()?;
        for _ in 0..REFRESH_LIMIT_MS / POLL_MS {
            self.delay.delay_ms(POLL_MS);
            let busy = self.is_busy()?;
            if started && !busy {
                return Ok(());
            }
            started |= busy;
        }
        Err(if started {
            Error::Timeout("refresh")
        } else {
            Error::NoRefresh
        })
    }

    fn send(&mut self, command: u8, data: &[u8]) -> Result<(), Error> {
        let sent = self.begin(command).and_then(|()| self.write_data(data));
        let ended = self.end();
        sent.and(ended)
    }

    /// Selects the chip and sends a command, leaving it ready for data.
    fn begin(&mut self, command: u8) -> Result<(), Error> {
        self.cs.set_low().map_err(|_| Error::Pin)?;
        self.dc.set_low().map_err(|_| Error::Pin)?;
        self.spi.write(&[command]).map_err(|_| Error::Spi)?;
        self.spi.flush().map_err(|_| Error::Spi)?;
        self.dc.set_high().map_err(|_| Error::Pin)
    }

    fn write_data(&mut self, data: &[u8]) -> Result<(), Error> {
        for chunk in data.chunks(CHUNK_BYTES) {
            self.spi.write(chunk).map_err(|_| Error::Spi)?;
        }
        self.spi.flush().map_err(|_| Error::Spi)
    }

    fn end(&mut self) -> Result<(), Error> {
        self.cs.set_high().map_err(|_| Error::Pin)?;
        self.dc.set_low().map_err(|_| Error::Pin)
    }
}

/// A picture on its way to the panel. Chip select stays low until it ends.
pub struct Upload<'a, SPI, CS, DC, RESET, BUSY, DELAY>
where
    CS: OutputPin,
{
    panel: &'a mut E673<SPI, CS, DC, RESET, BUSY, DELAY>,
    sent: usize,
}

impl<SPI, CS, DC, RESET, BUSY, DELAY> Upload<'_, SPI, CS, DC, RESET, BUSY, DELAY>
where
    SPI: SpiBus,
    CS: OutputPin,
    DC: OutputPin,
    RESET: OutputPin,
    BUSY: InputPin,
    DELAY: DelayNs,
{
    pub fn write(&mut self, pixels: &[u8]) -> Result<(), Error> {
        if pixels.len() > PIXEL_BYTES - self.sent {
            return Err(Error::PixelCount);
        }
        self.panel.write_data(pixels)?;
        self.sent += pixels.len();
        Ok(())
    }

    /// Shows the picture. Takes 20 to 35 seconds.
    pub fn refresh(self) -> Result<(), Error> {
        if self.sent != PIXEL_BYTES {
            return Err(Error::PixelCount);
        }
        self.panel.end()?;
        self.panel.refresh()
    }
}

impl<SPI, CS, DC, RESET, BUSY, DELAY> Drop for Upload<'_, SPI, CS, DC, RESET, BUSY, DELAY>
where
    CS: OutputPin,
{
    fn drop(&mut self) {
        let _ = self.panel.cs.set_high();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::convert::Infallible;
    use std::rc::Rc;

    use embedded_hal::{digital, spi};

    use super::*;

    /// How the fake panel's busy pin behaves after a refresh command.
    #[derive(Clone, Copy, PartialEq)]
    enum Refresh {
        Normal,
        NeverBusy,
        Stuck,
    }

    /// Records what a real panel would receive.
    struct Fake {
        cs: bool,
        dc: bool,
        now_ms: u64,
        busy_until: u64,
        refresh: Refresh,
        resets: u32,
        commands: Vec<(u8, Vec<u8>)>,
        largest_write: usize,
    }

    #[derive(Clone)]
    struct Shared(Rc<RefCell<Fake>>);
    struct Cs(Shared);
    struct Dc(Shared);
    struct Reset(Shared);
    struct Busy(Shared);

    impl spi::ErrorType for Shared {
        type Error = Infallible;
    }
    impl SpiBus for Shared {
        fn read(&mut self, _: &mut [u8]) -> Result<(), Infallible> {
            unreachable!()
        }
        fn transfer(&mut self, _: &mut [u8], _: &[u8]) -> Result<(), Infallible> {
            unreachable!()
        }
        fn transfer_in_place(&mut self, _: &mut [u8]) -> Result<(), Infallible> {
            unreachable!()
        }
        fn flush(&mut self) -> Result<(), Infallible> {
            Ok(())
        }
        fn write(&mut self, words: &[u8]) -> Result<(), Infallible> {
            let mut f = self.0.borrow_mut();
            assert!(!f.cs, "wrote without selecting the chip");
            f.largest_write = f.largest_write.max(words.len());
            if f.dc {
                f.commands.last_mut().unwrap().1.extend(words);
            } else {
                assert_eq!(words.len(), 1);
                f.commands.push((words[0], vec![]));
                if words[0] == DRF {
                    f.busy_until = match f.refresh {
                        Refresh::Normal => f.now_ms + 25_000,
                        Refresh::NeverBusy => 0,
                        Refresh::Stuck => u64::MAX,
                    };
                } else if words[0] == POF {
                    f.busy_until = f.now_ms + 150;
                }
            }
            Ok(())
        }
    }
    impl DelayNs for Shared {
        fn delay_ns(&mut self, ns: u32) {
            self.0.borrow_mut().now_ms += u64::from(ns / 1_000_000);
        }
        fn delay_ms(&mut self, ms: u32) {
            self.0.borrow_mut().now_ms += u64::from(ms);
        }
    }

    macro_rules! output {
        ($pin:ident, $f:ident, $level:ident => $action:expr) => {
            impl digital::ErrorType for $pin {
                type Error = Infallible;
            }
            impl OutputPin for $pin {
                fn set_low(&mut self) -> Result<(), Infallible> {
                    let ($f, $level) = (&mut *self.0.0.borrow_mut(), false);
                    $action;
                    Ok(())
                }
                fn set_high(&mut self) -> Result<(), Infallible> {
                    let ($f, $level) = (&mut *self.0.0.borrow_mut(), true);
                    $action;
                    Ok(())
                }
            }
        };
    }
    output!(Cs, f, level => f.cs = level);
    output!(Dc, f, level => f.dc = level);
    output!(Reset, f, level => f.resets += u32::from(!level));

    impl digital::ErrorType for Busy {
        type Error = Infallible;
    }
    impl InputPin for Busy {
        fn is_high(&mut self) -> Result<bool, Infallible> {
            let f = self.0.0.borrow();
            Ok(f.now_ms >= f.busy_until)
        }
        fn is_low(&mut self) -> Result<bool, Infallible> {
            self.is_high().map(|high| !high)
        }
    }

    type Panel = E673<Shared, Cs, Dc, Reset, Busy, Shared>;

    fn panel(refresh: Refresh) -> (Panel, Rc<RefCell<Fake>>) {
        let fake = Rc::new(RefCell::new(Fake {
            cs: true,
            dc: false,
            now_ms: 0,
            busy_until: 0,
            refresh,
            resets: 0,
            commands: vec![],
            largest_write: 0,
        }));
        let s = Shared(fake.clone());
        let panel = E673 {
            spi: s.clone(),
            cs: Cs(s.clone()),
            dc: Dc(s.clone()),
            reset: Reset(s.clone()),
            busy: Busy(s.clone()),
            delay: s,
        };
        (panel, fake)
    }

    fn picture() -> Vec<u8> {
        (0..PIXEL_BYTES).map(|i| (i % 251) as u8).collect()
    }

    /// Written out from Pimoroni's `setup()` and `_update()`, using plain
    /// numbers so that a wrong constant above can't hide.
    fn pimoroni_sequence(pixels: Vec<u8>) -> Vec<(u8, Vec<u8>)> {
        vec![
            (0xAA, vec![0x49, 0x55, 0x20, 0x08, 0x09, 0x18]),
            (0x01, vec![0x3F]),
            (0x00, vec![0x5F, 0x69]),
            (0x05, vec![0x40, 0x1F, 0x1F, 0x2C]),
            (0x08, vec![0x6F, 0x1F, 0x1F, 0x22]),
            (0x06, vec![0x6F, 0x1F, 0x17, 0x17]),
            (0x03, vec![0x00, 0x54, 0x00, 0x44]),
            (0x60, vec![0x02, 0x00]),
            (0x30, vec![0x08]),
            (0x50, vec![0x3F]),
            (0x61, vec![0x03, 0x20, 0x01, 0xE0]),
            (0xE3, vec![0x2F]),
            (0x82, vec![0x01]),
            (0x10, pixels),
            (0x04, vec![]),
            (0x06, vec![0x6F, 0x1F, 0x17, 0x49]),
            (0x12, vec![0x00]),
            (0x02, vec![0x00]),
            (0x00, vec![0x4F, 0x6E]),
        ]
    }

    #[test]
    fn sends_exactly_what_pimoroni_sends() {
        let (mut panel, fake) = panel(Refresh::Normal);
        panel.draw(&picture()).unwrap();
        let f = fake.borrow();
        assert_eq!(f.commands, pimoroni_sequence(picture()));
        assert_eq!(f.resets, 1);
        assert!(f.cs, "chip left selected");
        assert!(f.largest_write <= 4096);
        assert!(f.now_ms >= 25_000, "did not wait for the refresh");
    }

    #[test]
    fn pieces_give_the_same_result() {
        let (mut panel, fake) = panel(Refresh::Normal);
        let mut upload = panel.start().unwrap();
        for piece in picture().chunks(1001) {
            upload.write(piece).unwrap();
        }
        upload.refresh().unwrap();
        assert_eq!(fake.borrow().commands, pimoroni_sequence(picture()));
    }

    #[test]
    fn wrong_size_never_refreshes() {
        for size in [0, PIXEL_BYTES - 1, PIXEL_BYTES + 1] {
            let (mut panel, fake) = panel(Refresh::Normal);
            assert_eq!(panel.draw(&vec![0x11; size]), Err(Error::PixelCount));
            let f = fake.borrow();
            assert!(f.commands.iter().all(|(c, _)| *c != PON && *c != DRF));
            assert!(f.cs, "chip left selected");
        }
    }

    #[test]
    fn dropped_upload_keeps_the_old_picture() {
        let (mut panel, fake) = panel(Refresh::Normal);
        let mut upload = panel.start().unwrap();
        upload.write(&picture()).unwrap();
        drop(upload);
        assert!(fake.borrow().cs);
        assert_eq!(fake.borrow().commands.last().unwrap().0, DTM1);
    }

    #[test]
    fn failed_refresh_is_reported_and_powers_off() {
        for (refresh, error) in [
            (Refresh::NeverBusy, Error::NoRefresh),
            (Refresh::Stuck, Error::Timeout("refresh")),
        ] {
            let (mut panel, fake) = panel(refresh);
            assert_eq!(panel.draw(&picture()), Err(error));
            let f = fake.borrow();
            assert!(f.commands.iter().any(|(c, _)| *c == POF));
            assert!((40_000..60_000).contains(&f.now_ms), "took {} ms", f.now_ms);
        }
    }
}
