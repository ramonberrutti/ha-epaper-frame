//! Reads the panel type that Pimoroni stores on the board.
//!
//! Based on Pimoroni's `eeprom.py`. MIT licence, Copyright (c) 2018 Pimoroni
//! Ltd. See LICENSE-PIMORONI.

use core::fmt;

use embedded_hal::i2c::I2c;

pub const ADDRESS: u8 = 0x50;
const LENGTH: usize = 29;

#[derive(Debug, PartialEq, Eq)]
pub struct PanelInfo {
    pub width: u16,
    pub height: u16,
    pub colour: u8,
    /// Board version times ten.
    pub board_version: u8,
    pub display_variant: u8,
}

impl PanelInfo {
    pub fn read<I: I2c>(i2c: &mut I) -> Result<Self, I::Error> {
        let mut data = [0; LENGTH];
        // One combined transfer. Without a stop in between, the two zeros can
        // only be taken as an address, never written to the EEPROM.
        i2c.write_read(ADDRESS, &[0, 0], &mut data)?;
        Ok(Self::parse(&data))
    }

    fn parse(d: &[u8; LENGTH]) -> Self {
        Self {
            width: u16::from_le_bytes([d[0], d[1]]),
            height: u16::from_le_bytes([d[2], d[3]]),
            colour: d[4],
            board_version: d[5],
            display_variant: d[6],
        }
    }

    /// Whether the driver in this crate is the right one for the panel.
    pub fn is_supported(&self) -> bool {
        matches!(self.display_variant, 22 | 26)
    }

    pub fn name(&self) -> &'static str {
        match self.display_variant {
            14 => "7-Colour (UC8159)",
            15 | 16 => "7-Colour 640x400 (UC8159)",
            20 => "7-Colour 800x480 (AC073TC1A)",
            21 => "Spectra 6 13.3 1600 x 1200 (EL133UF1)",
            22 => "Spectra 6 7.3 800 x 480 (E673)",
            25 => "Spectra 6 4.0 600 x 400 (E640)",
            26 => "Spectra 6 7.3 800 x 480 (E673) AC",
            27 => "Spectra 6 13.3 1600 x 1200 (EL133UF1) AC",
            _ => "not a known Inky Impression",
        }
    }
}

impl fmt::Display for PanelInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Panel:           {}", self.name())?;
        writeln!(f, "Display variant: {}", self.display_variant)?;
        writeln!(f, "Size:            {}x{}", self.width, self.height)?;
        writeln!(f, "Colour type:     {}", self.colour)?;
        let (major, minor) = (self.board_version / 10, self.board_version % 10);
        writeln!(f, "Board version:   {major}.{minor}")?;
        write!(
            f,
            "Supported:       {}",
            if self.is_supported() { "yes" } else { "no" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pimoroni_layout() {
        // struct.pack("<HHBBB22p", 800, 480, 6, 12, 22, b"2025-01-01")
        let mut data = [0; LENGTH];
        data[..8].copy_from_slice(&[0x20, 0x03, 0xE0, 0x01, 6, 12, 22, 10]);
        let info = PanelInfo::parse(&data);
        assert_eq!((info.width, info.height), (800, 480));
        assert_eq!((info.colour, info.board_version), (6, 12));
        assert!(info.is_supported());
    }

    #[test]
    fn blank_eeprom_is_not_supported() {
        assert!(!PanelInfo::parse(&[0xFF; LENGTH]).is_supported());
        assert!(!PanelInfo::parse(&[0; LENGTH]).is_supported());
    }
}
