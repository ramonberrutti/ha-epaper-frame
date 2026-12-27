//! Waits for pictures over MQTT and draws them, one at a time.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use frame_core::file::write_atomic;
use frame_core::status::{State, Status};
use frame_core::{decode, stored_crc, topic};
use rumqttc::{Client, Event, LastWill, MqttOptions, Packet, QoS};

const RETRY: Duration = Duration::from_secs(5);

pub struct Settings {
    pub host: String,
    pub port: u16,
    pub login: Option<(String, String)>,
    pub state_folder: PathBuf,
}

type DrawResult = Result<(), Box<dyn Error>>;

/// The picture waiting to be drawn. A newer one replaces it.
#[derive(Default)]
struct Waiting {
    picture: Mutex<Option<Vec<u8>>>,
    arrived: Condvar,
}

/// Runs until the process is stopped.
pub fn run(
    settings: Settings,
    draw: impl FnMut(&[u8]) -> DrawResult + Send + 'static,
) -> Result<(), Box<dyn Error>> {
    let mut options = MqttOptions::new("photo-frame-screen", &settings.host, settings.port);
    options.set_keep_alive(Duration::from_secs(30));
    options.set_max_packet_size(topic::MAX_PACKET_BYTES, topic::MAX_PACKET_BYTES);
    options.set_last_will(LastWill::new(
        topic::FRAME_ONLINE,
        topic::OFFLINE,
        QoS::AtLeastOnce,
        true,
    ));
    if let Some((user, password)) = &settings.login {
        options.set_credentials(user, password);
    }
    let (client, mut connection) = Client::new(options, 64);

    let memory = Memory::load(&settings.state_folder);
    let status = Arc::new(Mutex::new(Status::new(State::Ready, memory.on_screen)));
    let waiting = Arc::new(Waiting::default());
    let drawing = Arc::new(Mutex::new(()));

    finish_drawing_before_exit(drawing.clone())?;
    let mut painter = Painter {
        draw,
        memory,
        report: {
            let (client, status) = (client.clone(), status.clone());
            move |new: Status| {
                let mut current = lock(&status);
                *current = new;
                publish(&client, topic::FRAME_STATUS, current.to_string());
            }
        },
    };
    let queue = waiting.clone();
    thread::spawn(move || {
        loop {
            let message = next_picture(&queue);
            let _drawing = lock(&drawing);
            painter.handle(&message);
        }
    });

    for event in connection.iter() {
        match event {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                println!("Connected to MQTT");
                publish(&client, topic::FRAME_ONLINE, topic::ONLINE.into());
                publish(&client, topic::FRAME_STATUS, lock(&status).to_string());
                if let Err(e) = client.try_subscribe(topic::PICTURE, QoS::AtLeastOnce) {
                    return Err(format!("cannot subscribe: {e}").into());
                }
            }
            Ok(Event::Incoming(Packet::Publish(message))) if message.topic == topic::PICTURE => {
                *lock(&waiting.picture) = Some(message.payload.to_vec());
                waiting.arrived.notify_one();
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("MQTT: {e}. Trying again in 5 seconds.");
                thread::sleep(RETRY);
            }
        }
    }
    Err("the MQTT connection ended".into())
}

fn next_picture(waiting: &Waiting) -> Vec<u8> {
    let mut picture = lock(&waiting.picture);
    loop {
        if let Some(message) = picture.take() {
            return message;
        }
        picture = waiting
            .arrived
            .wait(picture)
            .unwrap_or_else(|e| e.into_inner());
    }
}

/// Never blocks, because it is also called while handling MQTT events.
fn publish(client: &Client, topic: &str, payload: String) {
    if let Err(e) = client.try_publish(topic, QoS::AtLeastOnce, true, payload) {
        eprintln!("MQTT: cannot publish: {e}");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Stopping in the middle of a refresh would leave the panel's high voltage on.
fn finish_drawing_before_exit(drawing: Arc<Mutex<()>>) -> std::io::Result<()> {
    use signal_hook::consts::{SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM])?;
    thread::spawn(move || {
        if signals.forever().next().is_some() {
            let _finished = lock(&drawing);
            std::process::exit(0);
        }
    });
    Ok(())
}

/// Remembers the picture on the screen across restarts.
struct Memory {
    path: PathBuf,
    on_screen: Option<u32>,
}

impl Memory {
    fn load(folder: &Path) -> Self {
        let path = folder.join("on-screen");
        let on_screen = fs::read_to_string(&path)
            .ok()
            .and_then(|s| u32::from_str_radix(s.trim(), 16).ok());
        Self { path, on_screen }
    }

    fn set(&mut self, crc: Option<u32>) {
        self.on_screen = crc;
        let text = crc.map(|c| format!("{c:08x}")).unwrap_or_default();
        if let Err(e) = write_atomic(&self.path, text.as_bytes()) {
            eprintln!("Cannot remember the picture on the screen: {e}");
        }
    }
}

struct Painter<D, R> {
    draw: D,
    report: R,
    memory: Memory,
}

impl<D, R> Painter<D, R>
where
    D: FnMut(&[u8]) -> DrawResult,
    R: Fn(Status),
{
    fn handle(&mut self, message: &[u8]) {
        if let Err(e) = decode(message) {
            // The screen wasn't touched, so it still shows the last picture.
            return self.problem(&e.to_string());
        }
        let crc = Some(stored_crc(message));
        if crc != self.memory.on_screen {
            // Forget the old picture first. If the power goes during the
            // refresh, the next start then draws the picture again.
            self.memory.set(None);
            (self.report)(Status::new(State::Updating, None));
            if let Err(e) = (self.draw)(message) {
                return self.problem(&e.to_string());
            }
            self.memory.set(crc);
        }
        (self.report)(Status::new(State::Ready, crc));
    }

    fn problem(&self, detail: &str) {
        eprintln!("Problem: {detail}");
        let mut status = Status::new(State::Problem, self.memory.on_screen);
        status.detail = detail.replace('\n', " ");
        (self.report)(status);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use frame_core::{Colour, PIXEL_COUNT, encode};

    use super::*;

    #[test]
    fn draws_once_and_remembers() {
        let folder = tempfile::tempdir().unwrap();
        let picture = encode(&[Colour::Red; PIXEL_COUNT]);
        let other = encode(&[Colour::Blue; PIXEL_COUNT]);
        let crc = stored_crc(&picture);
        let (draws, fail) = (Cell::new(0), Cell::new(false));
        let reports = RefCell::new(vec![]);
        let painter = || Painter {
            draw: |_: &[u8]| {
                draws.set(draws.get() + 1);
                if fail.get() {
                    Err("broken".into())
                } else {
                    Ok(())
                }
            },
            report: |s: Status| reports.borrow_mut().push(s.to_string()),
            memory: Memory::load(folder.path()),
        };

        let mut first = painter();
        first.handle(&picture);
        assert_eq!(
            reports.take(),
            ["updating -".into(), format!("ready {crc:08x}")]
        );

        // The same picture again, also after a restart.
        first.handle(&picture);
        let mut second = painter();
        second.handle(&picture);
        assert_eq!(draws.get(), 1);
        assert_eq!(reports.take(), vec![format!("ready {crc:08x}"); 2]);

        // A damaged message leaves the picture alone.
        second.handle(&picture[..1000]);
        assert_eq!(draws.get(), 1);
        assert!(reports.take()[0].starts_with(&format!("problem {crc:08x} ")));

        // After a failure the screen's content is unknown, so draw again.
        fail.set(true);
        second.handle(&other);
        assert_eq!(reports.take()[1], "problem - broken");
        fail.set(false);
        painter().handle(&picture);
        assert_eq!(draws.get(), 3);
    }
}
