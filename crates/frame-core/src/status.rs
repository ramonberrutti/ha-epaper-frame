//! The frame's status message: `<state> <crc> [detail]`, for example
//! `ready 1a2b3c4d` or `problem - the screen stayed busy too long`.

use std::fmt;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    Updating,
    Problem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    /// The picture on the screen, or `None` if that isn't known.
    pub crc: Option<u32>,
    pub detail: String,
}

impl Status {
    pub fn new(state: State, crc: Option<u32>) -> Self {
        Self {
            state,
            crc,
            detail: String::new(),
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.state {
            State::Ready => "ready",
            State::Updating => "updating",
            State::Problem => "problem",
        })?;
        match self.crc {
            Some(crc) => write!(f, " {crc:08x}")?,
            None => write!(f, " -")?,
        }
        if !self.detail.is_empty() {
            write!(f, " {}", self.detail)?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidStatus;

impl FromStr for Status {
    type Err = InvalidStatus;

    fn from_str(s: &str) -> Result<Self, InvalidStatus> {
        let mut parts = s.splitn(3, ' ');
        let state = match parts.next() {
            Some("ready") => State::Ready,
            Some("updating") => State::Updating,
            Some("problem") => State::Problem,
            _ => return Err(InvalidStatus),
        };
        let crc = match parts.next() {
            Some("-") => None,
            Some(hex) => Some(u32::from_str_radix(hex, 16).map_err(|_| InvalidStatus)?),
            None => return Err(InvalidStatus),
        };
        let detail = parts.next().unwrap_or_default().to_owned();
        Ok(Self { state, crc, detail })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let mut status = Status::new(State::Ready, Some(0x1a2b));
        assert_eq!(status.to_string(), "ready 00001a2b");
        assert_eq!(status.to_string().parse(), Ok(status.clone()));

        status = Status::new(State::Problem, None);
        status.detail = "no reaction from the screen".into();
        assert_eq!(status.to_string(), "problem - no reaction from the screen");
        assert_eq!(status.to_string().parse(), Ok(status));
    }

    #[test]
    fn rejects_other_text() {
        for text in ["", "ready", "ready xyz", "unknown -"] {
            assert_eq!(text.parse::<Status>(), Err(InvalidStatus), "{text:?}");
        }
    }
}
