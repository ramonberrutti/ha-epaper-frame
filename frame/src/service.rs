//! Decides who may do what: pairing, pictures and recovery.

use std::error::Error;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use rustls::ServerConfig;
use serde_json::{Value, json};

use crate::http::{Request, Response};
use crate::pairing::{self, Keys};
use crate::picture::{HEIGHT, WIDTH, decode, stored_crc};
use crate::screen::{Item, Screen};
use crate::store::{self, Store};
use crate::tls::{self, Certificate};

pub const MODEL: &str = "Inky Impression 7.3 (Spectra 6)";

const MAX_WRONG_CODES: u32 = 5;
const QUICK_STARTS: u32 = 5;

const ID: &str = "id";
const OWN: &str = "certificate.json";
const HOME_ASSISTANT: &str = "home-assistant.der";

#[derive(Clone, Copy)]
pub struct Limits {
    /// A start that lasts longer than this isn't a quick one.
    pub quick_start: Duration,
    /// How long pairing mode lasts on a frame that is already paired.
    pub pairing_mode: Duration,
    /// How long a pairing may stay unfinished.
    pub attempt: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            quick_start: Duration::from_secs(60),
            pairing_mode: Duration::from_secs(10 * 60),
            attempt: Duration::from_secs(60),
        }
    }
}

/// What a connection was allowed to do when it was opened.
#[derive(PartialEq)]
pub enum Access {
    /// No certificate was asked for.
    Anyone,
    /// Home Assistant proved that it has this certificate.
    HomeAssistant(Vec<u8>),
}

enum Mode {
    /// The saved Home Assistant is in control.
    Paired(Vec<u8>),
    /// A code is on the screen.
    Pairing(Pairing),
    /// The code was right. Waits for the new certificate to be used, which
    /// proves that Home Assistant got the answer.
    Trial {
        certificate: Vec<u8>,
        until: Instant,
        /// When to go back to the old pairing, if there is one.
        mode_ends: Option<Instant>,
    },
}

struct Pairing {
    code: String,
    wrong: u32,
    attempt: Option<(Keys, Instant)>,
    ends: Option<Instant>,
}

struct State {
    own: Certificate,
    mode: Mode,
    /// When this start stops being a quick one.
    settled: Option<Instant>,
    /// Wi-Fi setup is using the screen.
    setup: bool,
}

pub struct Service {
    pub id: String,
    pub name: String,
    boot: String,
    limits: Limits,
    store: Store,
    screen: Screen,
    state: Mutex<State>,
}

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

impl Service {
    /// `boot` must be different each time the device starts.
    pub fn new(store: Store, screen: Screen, boot: &str, limits: Limits) -> Result<Self> {
        let starts = store::count_start(&store, boot)?;
        let now = Instant::now();
        let id = match store.read(ID)? {
            Some(id) => String::from_utf8(id)?,
            None => {
                let id = format!("{:016x}", random()?);
                store.write(ID, id.as_bytes())?;
                id
            }
        };
        if id.len() != 16 || !id.is_ascii() {
            return Err("the saved ID is damaged".into());
        }
        let own = match store.read(OWN)? {
            Some(json) => parse_certificate(&json).ok_or("the saved certificate is damaged")?,
            None => create_certificate(&store)?,
        };
        let saved = store.read(HOME_ASSISTANT)?;
        let quick = starts >= QUICK_STARTS;
        if quick {
            store::reset_starts(&store, boot)?;
        }
        let service = Self {
            name: format!("Photo frame {}", id[..4].to_uppercase()),
            id,
            boot: boot.to_owned(),
            limits,
            store,
            screen,
            state: Mutex::new(State {
                own,
                mode: Mode::Paired(vec![]), // replaced below
                settled: (starts > 0 && !quick).then_some(now + limits.quick_start),
                setup: false,
            }),
        };
        let mut state = service.state();
        match saved {
            Some(certificate) if !quick => {
                state.mode = Mode::Paired(certificate);
                // After a power cut or an unused pairing mode.
                service.show_paired();
            }
            saved => {
                let ends = saved.map(|_| now + limits.pairing_mode);
                state.mode = Mode::Pairing(service.new_code(ends)?);
            }
        }
        drop(state);
        Ok(service)
    }

    pub fn is_pairing(&self) -> bool {
        matches!(self.state().mode, Mode::Pairing(_))
    }

    /// How to treat a new connection.
    pub fn connection(&self) -> Result<(Arc<ServerConfig>, Access)> {
        let state = self.state();
        let access = match &state.mode {
            Mode::Pairing(_) => Access::Anyone,
            Mode::Paired(certificate) | Mode::Trial { certificate, .. } => {
                Access::HomeAssistant(certificate.clone())
            }
        };
        let allowed = match &access {
            Access::Anyone => None,
            Access::HomeAssistant(certificate) => Some(certificate.clone()),
        };
        Ok((tls::server(&state.own, allowed)?, access))
    }

    /// Call about once a second.
    pub fn tick(&self) {
        if let Err(e) = self.try_tick(Instant::now()) {
            eprintln!("Problem: {e}");
        }
    }

    /// The name of the frame's own Wi-Fi. In capitals, like the letters on the
    /// screen, so that it can be copied exactly.
    pub fn network_name(&self) -> String {
        format!("FRAME-{}", self.id[..4].to_uppercase())
    }

    /// Lends the screen to Wi-Fi setup.
    pub fn begin_setup(&self, network: &str, password: &str) {
        self.state().setup = true;
        self.screen.show(Item::WifiSetup {
            network: network.into(),
            password: password.into(),
        });
    }

    /// Brings back what the screen should show. `online` tells whether there is
    /// a new Wi-Fi.
    pub fn end_setup(&self, online: bool) -> Result<()> {
        let mut state = self.state();
        state.setup = false;
        let old = self.store.read(HOME_ASSISTANT)?;
        state.mode = match old {
            // Pairing needs a network, so without one the old pairing is best.
            Some(old) if !online || !matches!(state.mode, Mode::Pairing(_)) => Mode::Paired(old),
            old => {
                let ends = old.map(|_| Instant::now() + self.limits.pairing_mode);
                Mode::Pairing(self.new_code(ends)?)
            }
        };
        if matches!(state.mode, Mode::Paired(_)) {
            self.show_paired();
        }
        Ok(())
    }

    fn show_paired(&self) {
        if !self.screen.restore_photo() {
            self.screen.show(Item::Paired {
                name: self.name.clone(),
            });
        }
    }

    fn try_tick(&self, now: Instant) -> Result<()> {
        let mut state = self.state();
        if state.settled.is_some_and(|t| now >= t) {
            state.settled = None;
            store::reset_starts(&self.store, &self.boot)?;
        }
        if state.setup {
            return Ok(());
        }
        if let Mode::Trial {
            until, mode_ends, ..
        } = state.mode
            && now >= until
        {
            state.mode = Mode::Pairing(self.new_code(mode_ends)?);
        }
        if let Mode::Pairing(Pairing {
            ends: Some(ends), ..
        }) = state.mode
            && now >= ends
            && let Some(old) = self.store.read(HOME_ASSISTANT)?
        {
            state.mode = Mode::Paired(old);
            self.show_paired();
        }
        Ok(())
    }

    pub fn answer(&self, access: &Access, request: &Request) -> Response {
        self.try_answer(access, request).unwrap_or_else(|e| {
            eprintln!("Problem: {e}");
            Response::error(500, "the frame has a problem")
        })
    }

    fn try_answer(&self, access: &Access, request: &Request) -> Result<Response> {
        let mut state = self.state();
        // Things may have changed since the connection was opened.
        let paired = match (&state.mode, access) {
            (Mode::Pairing(_), Access::Anyone) => false,
            (
                Mode::Paired(current)
                | Mode::Trial {
                    certificate: current,
                    ..
                },
                Access::HomeAssistant(used),
            ) if current == used => true,
            _ => return Ok(Response::error(403, "not allowed")),
        };
        if state.setup {
            return Ok(Response::error(409, "Wi-Fi setup is in progress"));
        }
        if let Mode::Trial { certificate, .. } = &state.mode {
            let certificate = certificate.clone();
            self.store.write(HOME_ASSISTANT, &certificate)?;
            state.mode = Mode::Paired(certificate);
            self.show_paired();
        }

        Ok(match (&*request.method, &*request.path) {
            ("GET", "/info") => Response::ok(json!({
                "id": self.id,
                "name": self.name,
                "model": MODEL,
                "width": WIDTH,
                "height": HEIGHT,
                "api": 1,
                "paired": paired,
            })),
            ("POST", "/pair/start") if !paired => self.pair_start(&mut state, &request.body),
            ("POST", "/pair/finish") if !paired => self.pair_finish(&mut state, &request.body)?,
            ("GET", "/status") if paired => self.status(),
            ("PUT", "/image") if paired => self.image(&request.body),
            ("DELETE", "/pair") if paired => {
                self.unpair(&mut state)?;
                Response::ok(json!({}))
            }
            (_, "/info" | "/pair/start" | "/pair/finish" | "/status" | "/image" | "/pair") => {
                Response::error(403, "not allowed")
            }
            _ => Response::error(404, "no such request"),
        })
    }

    fn pair_start(&self, state: &mut State, body: &[u8]) -> Response {
        let Mode::Pairing(pairing) = &mut state.mode else {
            return Response::error(403, "not allowed");
        };
        let now = Instant::now();
        if pairing.attempt.as_ref().is_some_and(|(_, t)| now < *t) {
            return Response::error(409, "another pairing is in progress");
        }
        // Nobody can know the code before it is on the screen. This also keeps
        // guessing slow, because every fifth guess waits for a redraw.
        if !self.screen.shows_code(&pairing.code) {
            return Response::error(409, "the code is not on the screen yet");
        }
        let answer = field(body, "message").and_then(|m| pairing::answer(&pairing.code, &m));
        let Some((keys, message)) = answer else {
            return Response::error(400, "invalid message");
        };
        pairing.attempt = Some((keys, now + self.limits.attempt));
        Response::ok(json!({ "message": BASE64_STANDARD.encode(message) }))
    }

    fn pair_finish(&self, state: &mut State, body: &[u8]) -> Result<Response> {
        let Mode::Pairing(pairing) = &mut state.mode else {
            return Ok(Response::error(403, "not allowed"));
        };
        let now = Instant::now();
        // Each attempt gets one try, whatever the result.
        let keys = match pairing.attempt.take() {
            Some((keys, until)) if now < until => keys,
            _ => return Ok(Response::error(409, "start pairing first")),
        };
        let (Some(certificate), Some(proof)) = (field(body, "certificate"), field(body, "proof"))
        else {
            return Ok(Response::error(400, "invalid message"));
        };
        if !keys.check(&proof, &certificate, &state.own.certificate) {
            pairing.wrong += 1;
            if pairing.wrong >= MAX_WRONG_CODES {
                *pairing = self.new_code(pairing.ends)?;
            }
            return Ok(Response::error(403, "wrong code"));
        }
        if !tls::is_certificate(&certificate) {
            return Ok(Response::error(400, "invalid certificate"));
        }
        let proof = keys.proof(&certificate, &state.own.certificate);
        state.mode = Mode::Trial {
            certificate,
            until: now + self.limits.attempt,
            mode_ends: pairing.ends,
        };
        Ok(Response::ok(
            json!({ "proof": BASE64_STANDARD.encode(proof) }),
        ))
    }

    fn status(&self) -> Response {
        let status = self.screen.status();
        let state = match (&status.problem, status.busy) {
            (_, true) => "updating",
            (Some(_), _) => "problem",
            _ => "ready",
        };
        Response::ok(json!({
            "state": state,
            "crc": status.crc.map(|crc| format!("{crc:08x}")),
            "detail": status.problem,
        }))
    }

    fn image(&self, body: &[u8]) -> Response {
        if let Err(e) = decode(body) {
            return Response::error(400, &e.to_string());
        }
        let status = self.screen.status();
        if status.busy {
            return Response::error(409, "still drawing");
        }
        if status.crc != Some(stored_crc(body)) {
            self.screen.show(Item::Photo(body.to_vec()));
        }
        Response::ok(json!({}))
    }

    fn unpair(&self, state: &mut State) -> Result<()> {
        self.store.remove(HOME_ASSISTANT)?;
        self.screen.forget_photo();
        state.mode = Mode::Pairing(self.new_code(None)?);
        state.own = create_certificate(&self.store)?;
        Ok(())
    }

    /// Opens pairing with a new code, and draws it.
    fn new_code(&self, ends: Option<Instant>) -> Result<Pairing> {
        let code = format!("{:06}", random()? % 1_000_000);
        self.screen.show(Item::Code {
            name: self.name.clone(),
            code: code.clone(),
        });
        Ok(Pairing {
            code,
            wrong: 0,
            attempt: None,
            ends,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

pub fn random() -> Result<u64> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(u64::from_ne_bytes(bytes))
}

fn create_certificate(store: &Store) -> Result<Certificate> {
    let own = Certificate::create()?;
    let json = json!({
        "certificate": BASE64_STANDARD.encode(&own.certificate),
        "key": BASE64_STANDARD.encode(&own.key),
    });
    store
        .write(OWN, json.to_string().as_bytes())
        .map_err(|e: io::Error| format!("cannot save the certificate: {e}"))?;
    Ok(own)
}

fn parse_certificate(json: &[u8]) -> Option<Certificate> {
    Some(Certificate {
        certificate: field(json, "certificate")?,
        key: field(json, "key")?,
    })
}

/// A base64 value in a JSON object.
fn field(json: &[u8], name: &str) -> Option<Vec<u8>> {
    let json: Value = serde_json::from_slice(json).ok()?;
    BASE64_STANDARD.decode(json.get(name)?.as_str()?).ok()
}
