//! Runs both programs against a real Mosquitto broker, with a simulated screen.
//!
//! cargo build --workspace && cargo test -p frame-app --test end_to_end -- --ignored
//! Set MOSQUITTO if the broker isn't in the PATH.

use std::collections::HashMap;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use rumqttc::{Client, Event, MqttOptions, Packet, QoS};
use tempfile::TempDir;

/// A program that is stopped at the end of the test.
struct Program(Child);

impl Program {
    fn start(command: &mut Command) -> Self {
        Self(command.stdout(Stdio::null()).spawn().expect("cannot start"))
    }
    /// Like pulling the plug.
    fn kill(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
    /// Like a normal restart.
    fn stop(&mut self) {
        let id = self.0.id().to_string();
        Command::new("kill").arg(id).status().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
    }
}

type Seen = Arc<Mutex<HashMap<String, Vec<u8>>>>;

struct Home {
    folder: TempDir,
    port: u16,
    broker: Program,
    app: Program,
    frame: Program,
    client: Client,
    seen: Seen,
}

impl Home {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        for name in ["data", "state", "screen", "photos/special"] {
            fs::create_dir_all(path.join(name)).unwrap();
        }
        for (i, name) in ["a", "b", "c", "special/rain"].iter().enumerate() {
            let shade = 80 * i as u8;
            RgbImage::from_pixel(80, 48, Rgb([shade, 90, 200]))
                .save(path.join("photos").join(name).with_extension("png"))
                .unwrap();
        }
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        fs::write(
            path.join("broker.conf"),
            format!("listener {port} 127.0.0.1\nallow_anonymous true\n"),
        )
        .unwrap();

        let broker = start_broker(path, port);
        let app = start_app(path, port);
        let frame = start_frame(path, port);
        let (client, seen) = watch(port);
        let home = Self {
            folder,
            port,
            broker,
            app,
            frame,
            client,
            seen,
        };
        home.until("everything is online", || {
            home.is_online() && home.has("homeassistant/device/photo_frame/config")
        });
        home.until("ready", || home.state().contains("Ready"));
        home
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }
    fn send(&self, topic: &str, text: &str) {
        self.client
            .publish(topic, QoS::AtLeastOnce, false, text)
            .unwrap();
    }
    fn next(&self) {
        self.send("photo_frame/set/next", "PRESS");
    }
    fn text(&self, topic: &str) -> String {
        let seen = self.seen.lock().unwrap();
        String::from_utf8_lossy(seen.get(topic).map_or(&[], Vec::as_slice)).into_owned()
    }
    fn has(&self, topic: &str) -> bool {
        self.seen.lock().unwrap().contains_key(topic)
    }
    fn state(&self) -> String {
        self.text("photo_frame/state/status")
    }
    fn is_online(&self) -> bool {
        self.text("photo_frame/frame/online") == "online"
            && self.text("photo_frame/app/online") == "online"
    }
    fn draws(&self) -> usize {
        fs::read_dir(self.path().join("screen")).unwrap().count()
    }
    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "waited too long: {what}. Status: {}",
                self.state()
            );
            sleep(Duration::from_millis(20));
        }
    }
    fn until_shown(&self, title: &str) {
        let title = format!("\"title\":\"{title}\"");
        self.until(&title, || {
            self.text("photo_frame/state/info").contains(&title) && self.state().contains("Ready")
        });
    }
}

fn program(path: &Path, port: u16, file: &Path) -> Command {
    let mut command = Command::new(file);
    command
        .env("MQTT_HOST", "127.0.0.1")
        .env("MQTT_PORT", port.to_string())
        .env("FRAME_DATA", path.join("data"))
        .env("FRAME_PHOTOS", path.join("photos"))
        .env("STATE_DIRECTORY", path.join("state"))
        .env("SIMULATE_SECONDS", "1.0");
    command
}

fn start_app(path: &Path, port: u16) -> Program {
    Program::start(&mut program(
        path,
        port,
        Path::new(env!("CARGO_BIN_EXE_frame-app")),
    ))
}

fn start_frame(path: &Path, port: u16) -> Program {
    let file: PathBuf = Path::new(env!("CARGO_BIN_EXE_frame-app")).with_file_name("frame-pi");
    Program::start(
        program(path, port, &file)
            .arg("simulate")
            .arg(path.join("screen")),
    )
}

fn start_broker(path: &Path, port: u16) -> Program {
    let file = std::env::var("MOSQUITTO").unwrap_or_else(|_| "mosquitto".into());
    let broker = Program::start(
        Command::new(file)
            .arg("-c")
            .arg(path.join("broker.conf"))
            .stderr(Stdio::null()),
    );
    let start = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the broker did not start"
        );
        sleep(Duration::from_millis(20));
    }
    broker
}

/// Stands in for Home Assistant.
fn watch(port: u16) -> (Client, Seen) {
    let mut options = MqttOptions::new("home-assistant", "127.0.0.1", port);
    options.set_max_packet_size(4 << 20, 4 << 20);
    let (client, mut connection) = Client::new(options, 64);
    let seen = Seen::default();
    let (subscriber, messages) = (client.clone(), seen.clone());
    thread::spawn(move || {
        for event in connection.iter() {
            match event {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    subscriber.try_subscribe("#", QoS::AtLeastOnce).unwrap()
                }
                Ok(Event::Incoming(Packet::Publish(p))) => {
                    messages.lock().unwrap().insert(p.topic, p.payload.to_vec());
                }
                Ok(_) => {}
                Err(_) => sleep(Duration::from_millis(100)),
            }
        }
    });
    (client, seen)
}

#[test]
#[ignore = "needs mosquitto"]
fn photos_and_special_photos() {
    let home = Home::new();
    home.next();
    home.until("updating", || home.state().contains("Updating"));
    assert!(!home.has("photo_frame/state/image"));
    home.until_shown("a");
    assert_eq!(home.draws(), 1);
    let picture = home.seen.lock().unwrap()["photo_frame/frame/picture"].clone();
    assert_eq!(
        fs::read(home.path().join("screen/0000.epf")).unwrap(),
        picture
    );
    assert!(home.seen.lock().unwrap()["photo_frame/state/image"].starts_with(&[0xFF, 0xD8]));

    for _ in 0..4 {
        home.next();
    }
    home.until_shown("c");
    assert_eq!(home.draws(), 3, "extra presses count as one");

    home.send("photo_frame/set/show", "special/rain.png");
    home.until_shown("rain");
    home.send("photo_frame/set/show", "../data/state.json");
    home.until("a problem", || home.state().contains("no photo called"));

    fs::write(home.path().join("screen/fail"), "").unwrap();
    home.next();
    home.until("a frame problem", || {
        home.state().contains("simulated failure")
    });
    fs::remove_file(home.path().join("screen/fail")).unwrap();
    home.next();
    home.until("recovered", || home.state().contains("Ready"));
}

#[test]
#[ignore = "needs mosquitto"]
fn frame_restarts() {
    let mut home = Home::new();
    home.next();
    home.until_shown("a");

    home.frame.kill();
    home.until("offline", || !home.is_online());
    home.frame = start_frame(home.path(), home.port);
    home.until("online", || home.is_online());
    sleep(Duration::from_secs(2));
    assert_eq!(home.draws(), 1, "a restart must not redraw");

    // The plug is pulled during a refresh: the picture is drawn after all.
    home.next();
    home.until("updating", || {
        home.text("photo_frame/frame/status")
            .starts_with("updating")
    });
    home.frame.kill();
    assert_eq!(home.draws(), 1);
    home.frame = start_frame(home.path(), home.port);
    home.until_shown("b");
    assert_eq!(home.draws(), 2);

    // A normal stop during a refresh lets it finish.
    home.next();
    home.until("updating", || {
        home.text("photo_frame/frame/status")
            .starts_with("updating")
    });
    home.frame.stop();
    assert_eq!(home.draws(), 3);
    home.frame = start_frame(home.path(), home.port);
    home.until_shown("c");
    assert_eq!(home.draws(), 3);
}

#[test]
#[ignore = "needs mosquitto"]
fn app_broker_and_home_assistant_restart() {
    let mut home = Home::new();
    home.next();
    home.until_shown("a");

    home.app.kill();
    home.until("offline", || !home.is_online());
    home.app = start_app(home.path(), home.port);
    home.until("online", || home.is_online());
    home.next();
    home.until_shown("b");

    // Home Assistant asks for everything again.
    home.seen.lock().unwrap().clear();
    home.send("homeassistant/status", "online");
    home.until("discovery", || {
        home.has("homeassistant/device/photo_frame/config") && home.has("photo_frame/state/image")
    });

    // This broker saves nothing, so it forgets every retained message.
    home.broker.kill();
    home.seen.lock().unwrap().clear();
    home.broker = start_broker(home.path(), home.port);
    home.until("online again", || {
        home.is_online() && home.has("photo_frame/state/image")
    });
    assert_eq!(home.draws(), 2);
    home.next();
    home.until_shown("c");
    assert_eq!(home.draws(), 3);
}
