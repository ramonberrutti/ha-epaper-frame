//! Draws in the background, one picture at a time.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::message;
use crate::picture::stored_crc;
use crate::store::Store;

/// The last photo drawn, and the CRC of the photo on the screen now.
const LAST: &str = "last.epf";
const SHOWN: &str = "shown";

const RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Code {
        name: String,
        code: String,
    },
    /// Paired, but no photo has been chosen yet.
    Paired {
        name: String,
    },
    WifiSetup {
        network: String,
        password: String,
    },
    /// A complete picture file that has been checked.
    Photo(Vec<u8>),
}

impl Item {
    pub fn file(&self) -> Vec<u8> {
        match self {
            Self::Code { name, code } => message::pairing_code(name, code),
            Self::Paired { name } => message::paired(name),
            Self::WifiSetup { network, password } => message::wifi_setup(network, password),
            Self::Photo(file) => file.clone(),
        }
    }
}

pub type Draw = Box<dyn FnMut(&Item) -> Result<(), String> + Send>;

#[derive(Clone, Debug, PartialEq)]
enum Shown {
    /// Nothing that matters later.
    Other,
    Code(String),
    Photo(u32),
}

struct State {
    /// A newer item replaces one that is still waiting.
    next: Option<Item>,
    drawing: bool,
    shown: Shown,
    problem: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Status {
    pub busy: bool,
    pub crc: Option<u32>,
    pub problem: Option<String>,
}

#[derive(Clone)]
pub struct Screen {
    shared: Arc<(Mutex<State>, Condvar)>,
    store: Store,
}

impl Screen {
    pub fn start(store: Store, draw: Draw) -> std::io::Result<Self> {
        let shown = store
            .read(SHOWN)?
            .and_then(|text| u32::from_str_radix(std::str::from_utf8(&text).ok()?, 16).ok())
            .map_or(Shown::Other, Shown::Photo);
        let state = State {
            next: None,
            drawing: false,
            shown,
            problem: None,
        };
        let screen = Self {
            shared: Arc::new((Mutex::new(state), Condvar::new())),
            store,
        };
        let worker = screen.clone();
        thread::spawn(move || worker.work(draw));
        Ok(screen)
    }

    pub fn show(&self, item: Item) {
        self.state().next = Some(item);
        self.shared.1.notify_all();
    }

    /// Brings the last photo back, unless it is already there. Returns whether
    /// there is one.
    pub fn restore_photo(&self) -> bool {
        let last = self.store.read(LAST).unwrap_or_else(|e| {
            eprintln!("Cannot read the last photo: {e}");
            None
        });
        let Some(file) = last.filter(|file| crate::picture::decode(file).is_ok()) else {
            return false;
        };
        let mut state = self.state();
        if state.drawing || state.next.is_some() || state.shown != Shown::Photo(stored_crc(&file)) {
            state.next = Some(Item::Photo(file));
            self.shared.1.notify_all();
        }
        true
    }

    pub fn forget_photo(&self) {
        if let Err(e) = self.store.remove(LAST) {
            eprintln!("Cannot remove the last photo: {e}");
        }
    }

    pub fn status(&self) -> Status {
        let state = self.state();
        Status {
            busy: state.drawing || state.next.is_some(),
            crc: match state.shown {
                Shown::Photo(crc) => Some(crc),
                _ => None,
            },
            problem: state.problem.clone(),
        }
    }

    /// Whether someone looking at the frame can read this code.
    pub fn shows_code(&self, code: &str) -> bool {
        let state = self.state();
        !state.drawing && state.next.is_none() && state.shown == Shown::Code(code.to_owned())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.shared.0.lock().unwrap()
    }

    /// Nobody would send the frame's own messages again, so they get more chances.
    fn draw(&self, draw: &mut Draw, item: &Item) -> Result<(), String> {
        let mut result = draw(item);
        for _ in 0..2 {
            if result.is_ok() || matches!(item, Item::Photo(_)) || self.state().next.is_some() {
                break;
            }
            thread::sleep(RETRY);
            result = draw(item);
        }
        result
    }

    fn work(&self, mut draw: Draw) {
        loop {
            let mut state = self.state();
            let item = loop {
                if let Some(item) = state.next.take() {
                    break item;
                }
                state = self.shared.1.wait(state).unwrap();
            };
            state.drawing = true;
            state.shown = Shown::Other;
            drop(state);

            // Forget first, so a power cut while drawing causes a redraw.
            let result = self
                .store
                .remove(SHOWN)
                .map_err(|e| format!("cannot save: {e}"))
                .and_then(|()| self.draw(&mut draw, &item));
            if let (Ok(()), Item::Photo(file)) = (&result, &item) {
                let crc = format!("{:08x}", stored_crc(file));
                let saved = self.store.write(LAST, file);
                if let Err(e) = saved.and_then(|()| self.store.write(SHOWN, crc.as_bytes())) {
                    eprintln!("Cannot save the photo: {e}");
                }
            }

            let mut state = self.state();
            state.drawing = false;
            match result {
                Ok(()) => {
                    state.problem = None;
                    state.shown = match item {
                        Item::Code { code, .. } => Shown::Code(code),
                        Item::Photo(file) => Shown::Photo(stored_crc(&file)),
                        Item::Paired { .. } | Item::WifiSetup { .. } => Shown::Other,
                    };
                }
                Err(e) => {
                    eprintln!("Cannot draw: {e}");
                    state.problem = Some(e);
                }
            }
        }
    }
}
