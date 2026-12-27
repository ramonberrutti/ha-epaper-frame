//! Connects the app to Home Assistant's MQTT broker.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use frame_app::app::{App, Publish, Settings};
use frame_app::discovery::{APP_ONLINE, SUBSCRIPTIONS};
use frame_core::topic;
use rumqttc::{Client, Event, LastWill, MqttOptions, Packet, QoS};
use serde::Deserialize;

const RETRY: Duration = Duration::from_secs(5);

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("frame-app: {e}");
            ExitCode::FAILURE
        }
    }
}

enum Message {
    Connected,
    Received(String, Vec<u8>),
}

struct Mqtt(Client);

impl Publish for Mqtt {
    fn publish(&mut self, topic: &str, payload: Vec<u8>) {
        if let Err(e) = self.0.publish(topic, QoS::AtLeastOnce, true, payload) {
            eprintln!("MQTT: cannot publish: {e}");
        }
    }
}

fn run() -> Result<()> {
    let data = folder("FRAME_DATA", "/data");
    let options = Options::read(&data.join("options.json"))?;
    let settings = Settings {
        photos: folder("FRAME_PHOTOS", "/media/frame"),
        data,
        family_name: options.family_name,
        rotate_180: options.rotate_180,
    };

    let (client, mut connection) = Client::new(broker()?, 64);
    let (sender, messages) = mpsc::channel();
    // Its own thread, so that converting a big photo never drops the connection.
    thread::spawn(move || {
        for event in connection.iter() {
            let message = match event {
                Ok(Event::Incoming(Packet::ConnAck(_))) => Message::Connected,
                // Commands are never retained. An old one must not run again.
                Ok(Event::Incoming(Packet::Publish(p)))
                    if p.retain && p.topic.starts_with("photo_frame/set/") =>
                {
                    continue;
                }
                Ok(Event::Incoming(Packet::Publish(p))) => {
                    Message::Received(p.topic, p.payload.to_vec())
                }
                Ok(_) => continue,
                Err(e) => {
                    eprintln!("MQTT: {e}. Trying again in 5 seconds.");
                    thread::sleep(RETRY);
                    continue;
                }
            };
            if sender.send(message).is_err() {
                return;
            }
        }
    });

    let mut app = App::new(settings, Mqtt(client.clone()));
    loop {
        let wait = app.next_tick().map_or(Duration::from_secs(3600), |t| {
            t.saturating_duration_since(Instant::now())
        });
        match messages.recv_timeout(wait) {
            Ok(Message::Connected) => {
                println!("Connected to MQTT");
                app.announce();
                for topic in SUBSCRIPTIONS {
                    client.subscribe(topic, QoS::AtLeastOnce)?;
                }
            }
            Ok(Message::Received(topic, payload)) => app.handle(&topic, &payload, Instant::now()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("the MQTT connection ended".into()),
        }
        app.tick(Instant::now());
    }
}

fn folder(variable: &str, default: &str) -> PathBuf {
    std::env::var_os(variable)
        .unwrap_or_else(|| default.into())
        .into()
}

/// The settings on the app's Configuration page.
#[derive(Deserialize)]
#[serde(default)]
struct Options {
    family_name: String,
    rotate_180: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            family_name: "Family photos".into(),
            rotate_180: false,
        }
    }
}

impl Options {
    fn read(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        Ok(serde_json::from_slice(&std::fs::read(path)?)?)
    }
}

#[derive(Deserialize)]
struct Login {
    host: String,
    port: u16,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    ssl: bool,
}

fn broker() -> Result<MqttOptions> {
    let login = login()?;
    if login.ssl {
        return Err("MQTT brokers that need TLS are not supported".into());
    }
    let mut options = MqttOptions::new("photo-frame-app", login.host, login.port);
    options.set_keep_alive(Duration::from_secs(30));
    options.set_max_packet_size(topic::MAX_PACKET_BYTES, MAX_OUTGOING_BYTES);
    options.set_last_will(LastWill::new(
        APP_ONLINE,
        topic::OFFLINE,
        QoS::AtLeastOnce,
        true,
    ));
    if !login.username.is_empty() {
        options.set_credentials(login.username, login.password);
    }
    Ok(options)
}

/// A detailed 800x480 JPEG can be larger than the picture for the frame.
const MAX_OUTGOING_BYTES: usize = 2 * 1024 * 1024;

/// Home Assistant provides the login. Outside it, use environment variables.
fn login() -> Result<Login> {
    if let Ok(host) = std::env::var("MQTT_HOST") {
        let text = |name| std::env::var(name).unwrap_or_default();
        return Ok(Login {
            host,
            port: text("MQTT_PORT").parse().unwrap_or(1883),
            username: text("MQTT_USERNAME"),
            password: text("MQTT_PASSWORD"),
            ssl: false,
        });
    }
    #[derive(Deserialize)]
    struct Answer {
        data: Login,
    }
    let token = std::env::var("SUPERVISOR_TOKEN")
        .map_err(|_| "set MQTT_HOST, or run this as a Home Assistant app")?;
    let answer = ureq::get("http://supervisor/services/mqtt")
        .header("Authorization", format!("Bearer {token}"))
        .call()
        .map_err(|e| format!("Home Assistant did not provide an MQTT login: {e}"))?
        .body_mut()
        .read_to_vec()?;
    Ok(serde_json::from_slice::<Answer>(&answer)?.data)
}
