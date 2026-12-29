//! What the frame remembers while it is unplugged.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

/// A folder of small files. Each one is replaced in one step, so a power cut
/// can't leave it half written.
#[derive(Clone)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn open(folder: impl Into<PathBuf>) -> io::Result<Self> {
        let folder = folder.into();
        fs::create_dir_all(&folder)?;
        Ok(Self { folder })
    }

    /// `None` if the file doesn't exist. Any other failure is an error, so that
    /// a bad SD card can't pass for a frame that was never paired.
    pub fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.folder.join(name)) {
            Ok(content) => Ok(Some(content)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn write(&self, name: &str, content: &[u8]) -> io::Result<()> {
        let temporary = self.folder.join(format!("{name}.tmp"));
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(content)?;
        file.sync_all()?;
        fs::rename(&temporary, self.folder.join(name))?;
        self.sync()
    }

    pub fn remove(&self, name: &str) -> io::Result<()> {
        match fs::remove_file(self.folder.join(name)) {
            Ok(()) => self.sync(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Makes a rename or removal last through a power cut.
    fn sync(&self) -> io::Result<()> {
        File::open(&self.folder)?.sync_all()
    }
}

/// Adds this start to the count of quick starts, and returns the new count.
/// Only the first call after the device starts counts, so restarting just the
/// program doesn't.
pub fn count_start(store: &Store, boot: &str) -> io::Result<u32> {
    let saved = store.read("starts")?.unwrap_or_default();
    let saved = String::from_utf8_lossy(&saved).into_owned();
    let (last_boot, count) = saved.split_once(' ').unwrap_or_default();
    if last_boot == boot {
        return Ok(0);
    }
    let count = count.parse::<u32>().unwrap_or(0).saturating_add(1);
    store.write("starts", format!("{boot} {count}").as_bytes())?;
    Ok(count)
}

pub fn reset_starts(store: &Store, boot: &str) -> io::Result<()> {
    store.write("starts", format!("{boot} 0").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_boot_once() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path()).unwrap();
        assert_eq!(count_start(&store, "a").unwrap(), 1);
        assert_eq!(count_start(&store, "a").unwrap(), 0, "program restarted");
        assert_eq!(count_start(&store, "b").unwrap(), 2);
        reset_starts(&store, "b").unwrap();
        assert_eq!(count_start(&store, "b").unwrap(), 0);
        assert_eq!(count_start(&store, "c").unwrap(), 1);
    }

    #[test]
    fn damaged_count_starts_again() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path()).unwrap();
        store.write("starts", b"\xff\xff nonsense").unwrap();
        assert_eq!(count_start(&store, "a").unwrap(), 1);
    }
}
