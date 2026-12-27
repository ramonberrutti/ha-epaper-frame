//! The screen driver and EEPROM reader. Both use only `embedded-hal`, so they
//! also build for boards without Linux.

pub mod e673;
pub mod eeprom;
