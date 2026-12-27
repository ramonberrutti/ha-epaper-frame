//! What the app does with each message. It knows nothing about the network,
//! so all of it can be tested without a broker.

use std::error::Error;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use frame_core::convert::{Options, Picture, convert};
use frame_core::file::write_atomic;
use frame_core::status::{State as FrameState, Status};
use frame_core::{stored_crc, topic};
use image::codecs::jpeg::JpegEncoder;
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::{discovery, photos};

/// Moving the colour slider redraws the photo once it has been still this long.
const COLOUR_DELAY: Duration = Duration::from_secs(10);
/// Stop waiting for the frame after this. A refresh takes 20 to 35 seconds.
const FRAME_LIMIT: Duration = Duration::from_secs(120);
/// Home Assistant refuses longer states.
const MAX_STATE: usize = 255;

const SURPRISE: &str = "Surprise me";
const WIKIPEDIA: &str = "Wikipedia";

/// Sends a retained message.
pub trait Publish {
    fn publish(&mut self, topic: &str, payload: Vec<u8>);
}

pub struct Settings {
    /// The folder with the photos.
    pub photos: PathBuf,
    /// The app's own folder.
    pub data: PathBuf,
    pub family_name: String,
    pub rotate_180: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    #[default]
    Surprise,
    Family,
    Wikipedia,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Shown {
    /// File name inside the photo folder.
    name: String,
    crc: u32,
    /// When it appeared, once the frame has confirmed it.
    changed: Option<String>,
}

/// Saved after every change.
#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    source: Source,
    colour: u8,
    /// Confirmed by the frame.
    current: Option<Shown>,
    /// Sent, but not yet confirmed.
    pending: Option<Shown>,
    /// Where the normal rotation has got to.
    last_family: Option<String>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            source: Source::default(),
            colour: 50,
            current: None,
            pending: None,
            last_family: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Request {
    Next,
    Show(String),
    Redraw,
}

pub struct App<P> {
    settings: Settings,
    out: P,
    saved: Saved,
    /// When the picture the frame is working on was sent.
    sent_at: Option<Instant>,
    /// What to do after that. A newer request replaces an older one.
    queued: Option<Request>,
    redraw_at: Option<Instant>,
    frame: Option<Status>,
    problem: Option<String>,
    note: String,
}

impl<P: Publish> App<P> {
    pub fn new(settings: Settings, out: P) -> Self {
        let path = settings.data.join("state.json");
        let saved = match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                eprintln!(
                    "Starting with default settings: {} is damaged: {e}",
                    path.display()
                );
                Saved::default()
            }),
            Err(_) => Saved::default(),
        };
        Self {
            settings,
            out,
            saved,
            sent_at: None,
            queued: None,
            redraw_at: None,
            frame: None,
            problem: None,
            note: String::new(),
        }
    }

    /// Publishes everything. Needed after connecting, and after Home Assistant
    /// restarts.
    pub fn announce(&mut self) {
        let sources = [SURPRISE, &self.settings.family_name, WIKIPEDIA];
        let message = discovery::message(&sources).to_string();
        self.publish(discovery::DISCOVERY, message);
        self.publish(discovery::APP_ONLINE, topic::ONLINE);
        self.publish_settings();
        self.publish_current();
        self.publish_status();
    }

    pub fn handle(&mut self, topic: &str, payload: &[u8], now: Instant) {
        let text = String::from_utf8_lossy(payload);
        let text = text.trim();
        match topic {
            discovery::NEXT => self.request(Request::Next, now),
            discovery::SHOW if !text.is_empty() => {
                self.request(Request::Show(text.to_owned()), now);
                // An empty box lets the same name be sent again.
                self.publish(discovery::SHOW_STATE, "");
            }
            discovery::SOURCE => {
                if let Some(source) = self.parse_source(text) {
                    self.saved.source = source;
                    self.save();
                }
                self.publish_settings();
            }
            discovery::COLOUR => {
                if let Some(colour) = text.parse().ok().filter(|c| (0.0..=100.0).contains(c)) {
                    let colour = f32::round(colour) as u8;
                    if colour != self.saved.colour {
                        self.saved.colour = colour;
                        self.save();
                        self.redraw_at = Some(now + COLOUR_DELAY);
                    }
                }
                self.publish_settings();
            }
            discovery::HOME_ASSISTANT if text == topic::ONLINE => self.announce(),
            topic::FRAME_STATUS => {
                if let Ok(status) = text.parse() {
                    self.frame_status(status, now);
                }
            }
            _ => {}
        }
    }

    /// When [`App::tick`] next has something to do.
    pub fn next_tick(&self) -> Option<Instant> {
        let limit = self.sent_at.map(|t| t + FRAME_LIMIT);
        limit.into_iter().chain(self.redraw_at).min()
    }

    pub fn tick(&mut self, now: Instant) {
        if self.sent_at.is_some_and(|t| now >= t + FRAME_LIMIT) {
            self.sent_at = None;
            self.problem = Some("The frame did not confirm the last photo".into());
            self.publish_status();
            self.run_queued(now);
        }
        if self.redraw_at.is_some_and(|t| now >= t) {
            self.redraw_at = None;
            self.request(Request::Redraw, now);
        }
    }

    fn request(&mut self, request: Request, now: Instant) {
        if self.sent_at.is_none() {
            self.perform(request, now);
        } else if request != Request::Redraw || self.queued.is_none() {
            // Any other waiting request will use the new colour anyway.
            self.queued = Some(request);
        }
    }

    fn run_queued(&mut self, now: Instant) {
        if self.sent_at.is_none()
            && let Some(request) = self.queued.take()
        {
            self.perform(request, now);
        }
    }

    fn perform(&mut self, request: Request, now: Instant) {
        self.note.clear();
        let result = match &request {
            Request::Next => self.prepare_next(),
            Request::Show(name) => self.prepare(name),
            Request::Redraw => match self.saved.current.clone() {
                Some(current) => self.prepare(&current.name),
                None => return,
            },
        };
        match result.and_then(|(name, picture)| self.send(name, &picture, now)) {
            Ok(()) => self.problem = None,
            Err(e) => {
                eprintln!("Problem: {e}");
                self.problem = Some(e.to_string());
            }
        }
        self.publish_status();
    }

    /// Goes through the family photos in turn, passing over unreadable ones.
    fn prepare_next(&mut self) -> Result<(String, Picture), Box<dyn Error>> {
        let album = photos::album(&self.settings.photos)
            .map_err(|e| format!("Cannot open the photo folder: {e}"))?;
        let mut notes = vec![];
        if self.saved.source == Source::Wikipedia {
            notes.push("Wikipedia is not available yet, so this is a family photo".to_owned());
        }
        if album.heic > 0 {
            notes.push(format!("{} HEIC photos were skipped", album.heic));
        }
        let mut found = None;
        for name in photos::in_turn(&album.photos, self.saved.last_family.as_deref()) {
            match self.prepare(&name) {
                Ok(ready) => {
                    found = Some(ready);
                    break;
                }
                Err(e) => notes.push(e.to_string()),
            }
        }
        self.note = notes.join(". ");
        let Some(ready) = found else {
            let reason = Some(self.note.as_str()).filter(|n| !n.is_empty());
            return Err(format!(
                "No photo to show. {}",
                reason.unwrap_or("The folder is empty")
            )
            .into());
        };
        self.saved.last_family = Some(ready.0.clone());
        Ok(ready)
    }

    fn prepare(&self, name: &str) -> Result<(String, Picture), Box<dyn Error>> {
        let path = photos::find(&self.settings.photos, name)
            .ok_or_else(|| format!("There is no photo called {name}"))?;
        let options = Options {
            saturation: f32::from(self.saved.colour) / 100.0,
            rotate_180: self.settings.rotate_180,
        };
        let picture = File::open(path)
            .map_err(Into::into)
            .and_then(|file| convert(BufReader::new(file), options).map_err(Box::<dyn Error>::from))
            .map_err(|e| format!("{name}: {e}"))?;
        Ok((name.to_owned(), picture))
    }

    fn send(
        &mut self,
        name: String,
        picture: &Picture,
        now: Instant,
    ) -> Result<(), Box<dyn Error>> {
        let mut jpeg = vec![];
        JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&picture.photo)?;
        write_atomic(&self.jpeg("pending"), &jpeg)?;
        self.saved.pending = Some(Shown {
            name,
            crc: stored_crc(&picture.message),
            changed: None,
        });
        self.save();
        self.sent_at = Some(now);
        self.out.publish(topic::PICTURE, picture.message.clone());
        Ok(())
    }

    fn frame_status(&mut self, status: Status, now: Instant) {
        let confirmed =
            |p: &mut Shown| status.state == FrameState::Ready && status.crc == Some(p.crc);
        if let Some(shown) = self.saved.pending.take_if(confirmed) {
            self.sent_at = None;
            self.problem = None;
            self.confirm(shown);
        } else if status.state == FrameState::Problem {
            self.sent_at = None;
        }
        self.frame = Some(status);
        self.publish_status();
        self.run_queued(now);
    }

    /// The photo is on the screen, so Home Assistant may show it.
    fn confirm(&mut self, mut shown: Shown) {
        // Redrawing the same photo in other colours is not a change.
        shown.changed = match self.saved.current.take() {
            Some(old) if old.name == shown.name => old.changed,
            _ => OffsetDateTime::now_utc()
                .replace_nanosecond(0)
                .ok()
                .and_then(|t| t.format(&Rfc3339).ok()),
        };
        if let Err(e) = fs::rename(self.jpeg("pending"), self.jpeg("current")) {
            eprintln!("Cannot save the current photo: {e}");
        }
        self.saved.current = Some(shown);
        self.save();
        self.publish_current();
    }

    fn jpeg(&self, name: &str) -> PathBuf {
        self.settings.data.join(name).with_extension("jpg")
    }

    fn save(&self) {
        let text = serde_json::to_vec_pretty(&self.saved).expect("state is always valid JSON");
        if let Err(e) = write_atomic(&self.settings.data.join("state.json"), &text) {
            eprintln!("Cannot save the settings: {e}");
        }
    }

    fn publish(&mut self, topic: &str, payload: impl Into<Vec<u8>>) {
        self.out.publish(topic, payload.into());
    }

    fn publish_settings(&mut self) {
        let source = match self.saved.source {
            Source::Surprise => SURPRISE,
            Source::Family => &self.settings.family_name,
            Source::Wikipedia => WIKIPEDIA,
        }
        .to_owned();
        self.publish(discovery::SOURCE_STATE, source);
        self.publish(discovery::COLOUR_STATE, self.saved.colour.to_string());
    }

    fn publish_current(&mut self) {
        let Some(current) = self.saved.current.clone() else {
            return;
        };
        if let Ok(jpeg) = fs::read(self.jpeg("current")) {
            self.publish(discovery::IMAGE_STATE, jpeg);
        }
        let title = Path::new(&current.name).file_stem().unwrap_or_default();
        let title: String = title.to_string_lossy().chars().take(MAX_STATE).collect();
        let info = json!({ "title": title, "author": null, "licence": null });
        self.publish(discovery::INFO_STATE, info.to_string());
        self.publish(
            discovery::CHANGED_STATE,
            current.changed.unwrap_or_default(),
        );
    }

    fn publish_status(&mut self) {
        let frame = self.frame.as_ref();
        let (state, detail) = if let Some(problem) = &self.problem {
            ("Problem", problem.clone())
        } else if let Some(frame) =
            frame.filter(|f| f.state == FrameState::Problem && self.sent_at.is_none())
        {
            ("Problem", format!("Frame: {}", frame.detail))
        } else if self.sent_at.is_some() || frame.is_some_and(|f| f.state == FrameState::Updating) {
            ("Updating", self.note.clone())
        } else {
            ("Ready", self.note.clone())
        };
        let message = json!({ "state": state, "detail": detail });
        self.publish(discovery::STATUS_STATE, message.to_string());
    }

    fn parse_source(&self, name: &str) -> Option<Source> {
        match name {
            SURPRISE => Some(Source::Surprise),
            WIKIPEDIA => Some(Source::Wikipedia),
            _ if name == self.settings.family_name => Some(Source::Family),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
