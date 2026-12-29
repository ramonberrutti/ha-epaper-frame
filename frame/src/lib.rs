//! The parts of the frame program that don't need a Pi.
//!
//! The screen driver and EEPROM reader use only `embedded-hal`, so they also
//! build for boards without Linux.

pub mod announce;
pub mod e673;
pub mod eeprom;
pub mod http;
pub mod message;
pub mod nmcli;
pub mod pairing;
pub mod picture;
pub mod portal;
pub mod screen;
pub mod service;
pub mod store;
pub mod tls;
pub mod wifi;
