//! The parts of the frame program that don't need a Pi.
//!
//! The screen driver and EEPROM reader use only `embedded-hal`, so they also
//! build for boards without Linux.

pub mod e673;
pub mod eeprom;
pub mod picture;
