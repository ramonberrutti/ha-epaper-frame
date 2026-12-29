//! Pretends to be the Wi-Fi, for tests. In its folder, `air` lists the networks
//! nearby, each line with a name, a tab and a password, and `saved` holds the
//! same for the one that the frame knows.

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;

use epaper_frame::wifi::{Choice, Found, Network};

pub struct SimulatedWifi {
    pub folder: PathBuf,
    pub address: SocketAddr,
}

impl SimulatedWifi {
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap_or_default()
    }
}

impl Network for SimulatedWifi {
    fn is_online(&self) -> bool {
        let saved = self.read("saved");
        self.read("air").lines().any(|line| line == saved)
    }

    fn has_saved(&self) -> io::Result<bool> {
        Ok(!self.read("saved").is_empty())
    }

    fn scan(&self) -> io::Result<Vec<Found>> {
        let air = self.read("air");
        let networks = air.lines().filter_map(|line| line.split_once('\t'));
        Ok(networks
            .map(|(name, password)| Found {
                name: name.into(),
                open: password.is_empty(),
            })
            .collect())
    }

    fn open(&self, _: &str, _: &str) -> io::Result<SocketAddr> {
        Ok(self.address)
    }

    fn close(&self) -> io::Result<()> {
        Ok(())
    }

    fn join(&self, choice: &Choice) -> io::Result<bool> {
        let wanted = format!("{}\t{}", choice.name, choice.password);
        let works = self.read("air").lines().any(|line| line == wanted);
        if works {
            fs::write(self.folder.join("saved"), wanted)?;
        }
        Ok(works)
    }
}
