use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use image::{Rgb, RgbImage};
use serde_json::Value;
use tempfile::TempDir;

use super::*;

#[derive(Clone, Default)]
struct Broker(Rc<RefCell<Messages>>);

#[derive(Default)]
struct Messages {
    retained: HashMap<String, Vec<u8>>,
    pictures: Vec<u32>,
}

impl Publish for Broker {
    fn publish(&mut self, topic: &str, payload: Vec<u8>) {
        let mut messages = self.0.borrow_mut();
        if topic == topic::PICTURE {
            messages.pictures.push(stored_crc(&payload));
        }
        messages.retained.insert(topic.into(), payload);
    }
}

struct Home {
    folder: TempDir,
    broker: Broker,
    app: App<Broker>,
    now: Instant,
}

impl Home {
    /// With photos a, b and c, and a special one.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("photos/special")).unwrap();
        fs::create_dir(folder.path().join("data")).unwrap();
        let broker = Broker::default();
        let app = Self::start(&folder, &broker);
        let home = Self {
            folder,
            broker,
            app,
            now: Instant::now(),
        };
        for (i, name) in ["a.jpg", "b.jpg", "c.jpg", "special/rain.jpg"]
            .iter()
            .enumerate()
        {
            home.add(name, 60 * i as u8);
        }
        home
    }

    fn start(folder: &TempDir, broker: &Broker) -> App<Broker> {
        let settings = Settings {
            photos: folder.path().join("photos"),
            data: folder.path().join("data"),
            family_name: "Family photos".into(),
            rotate_180: false,
        };
        App::new(settings, broker.clone())
    }

    fn restart(&mut self) {
        self.app = Self::start(&self.folder, &self.broker);
        self.app.announce();
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join("photos").join(name)
    }

    fn add(&self, name: &str, shade: u8) {
        let colour = Rgb([shade, 100, 255 - shade]);
        RgbImage::from_pixel(80, 48, colour)
            .save(self.path(name))
            .unwrap();
    }

    fn send(&mut self, topic: &str, payload: &str) {
        self.app.handle(topic, payload.as_bytes(), self.now);
    }

    fn pictures(&self) -> usize {
        self.broker.0.borrow().pictures.len()
    }

    /// The frame reports that it drew the last picture.
    fn drawn(&mut self) {
        let crc = *self.broker.0.borrow().pictures.last().unwrap();
        self.send(topic::FRAME_STATUS, "updating -");
        self.send(topic::FRAME_STATUS, &format!("ready {crc:08x}"));
    }

    fn text(&self, topic: &str) -> String {
        let messages = self.broker.0.borrow();
        let payload = messages.retained.get(topic).cloned().unwrap_or_default();
        String::from_utf8(payload).unwrap()
    }

    fn json(&self, topic: &str) -> Value {
        serde_json::from_str(&self.text(topic)).unwrap()
    }

    fn title(&self) -> String {
        self.json(discovery::INFO_STATE)["title"]
            .as_str()
            .unwrap()
            .into()
    }

    fn status(&self) -> (String, String) {
        let status = self.json(discovery::STATUS_STATE);
        let field = |name: &str| status[name].as_str().unwrap().to_owned();
        (field("state"), field("detail"))
    }

    fn wait(&mut self, seconds: u64) {
        self.now += Duration::from_secs(seconds);
        self.app.tick(self.now);
    }
}

#[test]
fn next_goes_through_the_photos_in_turn() {
    let mut home = Home::new();
    for expected in ["a", "b", "c", "a"] {
        home.send(discovery::NEXT, "PRESS");
        assert_eq!(home.status().0, "Updating");
        home.drawn();
        assert_eq!(home.title(), expected);
        assert_eq!(home.status(), ("Ready".into(), String::new()));
    }
}

#[test]
fn current_photo_waits_for_the_frame() {
    let mut home = Home::new();
    home.send(discovery::NEXT, "");
    let has_image = |home: &Home| {
        home.broker
            .0
            .borrow()
            .retained
            .contains_key(discovery::IMAGE_STATE)
    };
    home.send(topic::FRAME_STATUS, "ready 12345678");
    assert!(!has_image(&home), "another picture was confirmed");
    home.drawn();
    assert!(has_image(&home));
    let changed = home.text(discovery::CHANGED_STATE);
    assert!(changed.len() == 20 && changed.ends_with('Z'), "{changed}");
}

#[test]
fn extra_presses_count_as_one() {
    let mut home = Home::new();
    for _ in 0..5 {
        home.send(discovery::NEXT, "");
    }
    assert_eq!(home.pictures(), 1);
    home.drawn();
    assert_eq!(home.pictures(), 2);
    home.drawn();
    assert_eq!(home.pictures(), 2);
    assert_eq!(home.title(), "b");
}

#[test]
fn special_photo_is_shown_and_does_not_disturb_the_turn() {
    let mut home = Home::new();
    home.send(discovery::NEXT, "");
    home.drawn();
    home.send(discovery::SHOW, "special/rain.jpg");
    home.drawn();
    assert_eq!(home.title(), "rain");
    assert_eq!(home.text(discovery::SHOW_STATE), "");
    home.send(discovery::NEXT, "");
    home.drawn();
    assert_eq!(home.title(), "b");
}

#[test]
fn special_photo_waits_for_a_refresh() {
    let mut home = Home::new();
    home.send(discovery::NEXT, "");
    home.send(discovery::NEXT, "");
    home.send(discovery::SHOW, "special/rain.jpg");
    home.drawn();
    home.drawn();
    assert_eq!((home.title().as_str(), home.pictures()), ("rain", 2));
}

#[test]
fn missing_photo_is_a_problem_until_the_next_success() {
    let mut home = Home::new();
    home.send(discovery::SHOW, "../state.json");
    let (state, detail) = home.status();
    assert_eq!(state, "Problem");
    assert!(detail.contains("no photo called"), "{detail}");
    assert_eq!(home.pictures(), 0);
    home.send(discovery::NEXT, "");
    home.drawn();
    assert_eq!(home.status().0, "Ready");
}

#[test]
fn unreadable_photos_are_passed_over() {
    let mut home = Home::new();
    fs::write(home.path("a.jpg"), "not a photo").unwrap();
    fs::write(home.path("phone.heic"), "").unwrap();
    home.send(discovery::NEXT, "");
    home.drawn();
    assert_eq!(home.title(), "b");
    let (state, detail) = home.status();
    assert_eq!(state, "Ready");
    assert!(
        detail.contains("1 HEIC") && detail.contains("a.jpg"),
        "{detail}"
    );
}

#[test]
fn empty_folder_leaves_the_photo_up() {
    let mut home = Home::new();
    for name in ["a.jpg", "b.jpg", "c.jpg"] {
        fs::remove_file(home.path(name)).unwrap();
    }
    home.send(discovery::NEXT, "");
    assert_eq!((home.status().0.as_str(), home.pictures()), ("Problem", 0));
}

#[test]
fn colour_redraws_once_after_the_slider_stops() {
    let mut home = Home::new();
    home.send(discovery::NEXT, "");
    home.drawn();
    home.app.saved.current.as_mut().unwrap().changed = Some("earlier".into());
    home.send(discovery::COLOUR, "70");
    home.wait(6);
    home.send(discovery::COLOUR, "90.0");
    home.wait(6);
    assert_eq!(home.pictures(), 1);
    home.wait(6);
    assert_eq!(home.pictures(), 2);
    home.drawn();
    assert_eq!(home.text(discovery::COLOUR_STATE), "90");
    assert_eq!(home.title(), "a");
    assert_eq!(home.text(discovery::CHANGED_STATE), "earlier");
    for bad in ["101", "-1", "NaN", "red"] {
        home.send(discovery::COLOUR, bad);
    }
    assert_eq!(home.text(discovery::COLOUR_STATE), "90");
    assert_eq!(home.app.next_tick(), None);
}

#[test]
fn frame_problem_is_reported_and_can_be_retried() {
    let mut home = Home::new();
    home.send(discovery::NEXT, "");
    home.send(topic::FRAME_STATUS, "problem - no reaction");
    assert_eq!(
        home.status(),
        ("Problem".into(), "Frame: no reaction".into())
    );
    home.send(discovery::NEXT, "");
    assert_eq!(home.status().0, "Updating");
    home.drawn();
    assert_eq!(home.status().0, "Ready");
}

#[test]
fn silent_frame_does_not_block_the_app() {
    let mut home = Home::new();
    home.send(discovery::NEXT, "");
    home.wait(119);
    assert_eq!(home.status().0, "Updating");
    home.wait(1);
    assert_eq!(home.status().0, "Problem");
    // A late answer still counts.
    home.drawn();
    assert_eq!(
        (home.status().0.as_str(), home.title().as_str()),
        ("Ready", "a")
    );
}

#[test]
fn everything_survives_a_restart() {
    let mut home = Home::new();
    home.send(discovery::SOURCE, "Family photos");
    home.send(discovery::COLOUR, "80");
    home.send(discovery::NEXT, "");
    // Restarted while the frame was drawing.
    home.restart();
    home.drawn();
    assert_eq!(home.title(), "a");
    home.broker.0.borrow_mut().retained.clear();
    home.restart();
    assert_eq!(home.title(), "a");
    assert!(home.broker.0.borrow().retained[discovery::IMAGE_STATE].starts_with(&[0xFF, 0xD8]));
    assert_eq!(home.text(discovery::SOURCE_STATE), "Family photos");
    assert_eq!(home.text(discovery::COLOUR_STATE), "80");
    assert_eq!(home.pictures(), 1, "a restart must not send a picture");
    home.send(discovery::NEXT, "");
    home.drawn();
    assert_eq!(home.title(), "b");
}

#[test]
fn unknown_source_is_refused() {
    let mut home = Home::new();
    home.send(discovery::SOURCE, "Something else");
    assert_eq!(home.text(discovery::SOURCE_STATE), "Surprise me");
}

#[test]
fn discovery_has_eight_entities_and_follows_home_assistant() {
    let mut home = Home::new();
    home.send(discovery::HOME_ASSISTANT, "offline");
    assert!(home.broker.0.borrow().retained.is_empty());
    home.send(discovery::HOME_ASSISTANT, "online");
    let message = home.json(discovery::DISCOVERY);
    let components = message["components"].as_object().unwrap();
    assert_eq!(components.len(), 8);
    assert!(
        components
            .values()
            .all(|c| c["platform"].is_string() && c["unique_id"].is_string())
    );
}
