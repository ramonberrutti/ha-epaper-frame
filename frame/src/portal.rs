//! The small page for choosing a Wi-Fi. Only the frame's own network can open
//! it, and that has a password, so it is plain HTTP.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::http::{MAX_CONNECTIONS, Request, Slot, Timed, read_request, reason};
use crate::wifi::{Choice, Found};

const STYLE: &str = "\
body{font:18px system-ui,sans-serif;max-width:26em;margin:2em auto;padding:0 1em;color:#222}\
label{display:block;margin:1.2em 0 .3em}\
input,select,button{font:inherit;width:100%;box-sizing:border-box;padding:.6em}\
button{margin-top:1.5em;background:#1a5fb4;color:#fff;border:0;border-radius:.4em}\
.error{color:#a51d2d}";

/// Serves the page until it is dropped.
pub struct Portal {
    pub choices: Receiver<Choice>,
    stop: Arc<AtomicBool>,
    server: Option<JoinHandle<()>>,
}

struct Page {
    home: String,
    found: Vec<Found>,
    failed: Option<String>,
    choices: Mutex<Sender<Choice>>,
}

struct Answer {
    status: u16,
    location: Option<String>,
    html: String,
}

impl Portal {
    pub fn open(address: SocketAddr, found: &[Found], failed: Option<String>) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        // So that the server notices when it has to stop.
        listener.set_nonblocking(true)?;
        let (sender, choices) = channel();
        let home = match address.port() {
            80 => format!("http://{}/", address.ip()),
            _ => format!("http://{address}/"),
        };
        let page = Arc::new(Page {
            home,
            found: found.to_vec(),
            failed,
            choices: Mutex::new(sender),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let server = thread::spawn(move || serve(&listener, &page, &stopped));
        Ok(Self {
            choices,
            stop,
            server: Some(server),
        })
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
    }
}

fn serve(listener: &TcpListener, page: &Arc<Page>, stop: &AtomicBool) {
    let open = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::SeqCst) {
        let Ok((stream, _)) = listener.accept() else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let Some(slot) = Slot::take(&open, MAX_CONNECTIONS) else {
            continue;
        };
        let page = page.clone();
        thread::spawn(move || {
            let _slot = slot;
            let _ = handle(stream, &page);
        });
    }
}

fn handle(stream: TcpStream, page: &Page) -> io::Result<()> {
    // Some systems copy this from the listener.
    stream.set_nonblocking(false)?;
    let mut stream = Timed::new(stream)?;
    let answer = match read_request(&mut stream)? {
        Ok(request) => page.answer(&request),
        Err(refusal) => Answer::html(refusal.status, "<p>Invalid request</p>"),
    };
    let location = answer
        .location
        .map_or(String::new(), |to| format!("Location: {to}\r\n"));
    write!(
        stream,
        "HTTP/1.1 {} {}\r\n{location}Content-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{}",
        answer.status,
        reason(answer.status),
        answer.html.len(),
        answer.html,
    )?;
    stream.flush()?;
    stream.finish();
    Ok(())
}

impl Answer {
    fn html(status: u16, body: &str) -> Self {
        let html = format!(
            "<!DOCTYPE html><html lang=\"en\"><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width\">\
             <title>Photo frame</title><style>{STYLE}</style>{body}</html>"
        );
        Self {
            status,
            location: None,
            html,
        }
    }
}

impl Page {
    fn answer(&self, request: &Request) -> Answer {
        match (&*request.method, &*request.path) {
            ("GET", "/") => Answer::html(
                200,
                &self.form(self.failed.as_deref().map(|name| {
                    format!(
                        "The frame couldn't connect to {name}. Check the password and try again."
                    )
                })),
            ),
            ("POST", "/") => match choice(&request.body, &self.found) {
                Ok(choice) => {
                    let answer = trying(&choice.name, &self.home);
                    match self.choices.lock().unwrap().send(choice) {
                        Ok(()) => answer,
                        Err(_) => Answer::html(500, "<p>Setup is closed.</p>"),
                    }
                }
                Err(problem) => Answer::html(200, &self.form(Some(problem.into()))),
            },
            // Phones ask for a known page to see whether they have internet.
            // This answer makes them open ours.
            ("GET", _) => Answer {
                location: Some(self.home.clone()),
                ..Answer::html(302, "")
            },
            _ => Answer::html(404, "<p>Not found</p>"),
        }
    }

    fn form(&self, problem: Option<String>) -> String {
        let mut html = String::from("<h1>Connect the photo frame</h1>");
        if let Some(problem) = problem {
            let _ = write!(
                html,
                "<p class=\"error\" role=\"alert\">{}</p>",
                escape(&problem)
            );
        }
        html.push_str(
            "<form method=\"post\" action=\"/\"><label for=\"network\">Home Wi-Fi</label>\
             <select id=\"network\" name=\"network\">",
        );
        for network in &self.found {
            let name = escape(&network.name);
            let note = if network.open { " (no password)" } else { "" };
            let _ = write!(html, "<option value=\"={name}\">{name}{note}</option>");
        }
        html.push_str(
            "<option value=\"\">Another network</option></select>\
             <label for=\"other\">Name, only for another network</label>\
             <input id=\"other\" name=\"other\" autocapitalize=\"none\" autocorrect=\"off\">\
             <label for=\"password\">Password</label>\
             <input id=\"password\" name=\"password\" type=\"password\" autocomplete=\"off\">\
             <button>Connect</button></form>",
        );
        html
    }
}

fn trying(name: &str, home: &str) -> Answer {
    // Reloads, so that the form is back if the phone rejoins after a failure.
    Answer::html(
        200,
        &format!(
            "<meta http-equiv=\"refresh\" content=\"15;url={home}\"><h1>Connecting</h1>\
             <p>The frame is trying {}. Its own network closes meanwhile.</p>\
             <p>If it works, the setup screen disappears from the frame within a minute or \
             two, and you can close this page.</p>\
             <p>If not, the frame's network comes back. Join it again to retry.</p>",
            escape(name)
        ),
    )
}

fn choice(form: &[u8], found: &[Found]) -> Result<Choice, &'static str> {
    let field = |name: &str| {
        form.split(|&b| b == b'&')
            .filter_map(|pair| {
                let split = pair.iter().position(|&b| b == b'=')?;
                (pair[..split] == *name.as_bytes()).then(|| decode(&pair[split + 1..]))
            })
            .next()
            .unwrap_or_default()
    };
    let (listed, other, password) = (field("network"), field("other"), field("password"));
    let (name, hidden) = match listed.strip_prefix('=') {
        Some(name) => (name.to_owned(), false),
        None => (other, true),
    };
    if name.is_empty() {
        return Err("Type the name of the network.");
    }
    if name.len() > 32 || name.chars().any(char::is_control) {
        return Err("That isn't a valid network name.");
    }
    let open = found.iter().any(|n| n.name == name && n.open);
    let usual =
        (8..=63).contains(&password.len()) && password.bytes().all(|b| (0x20..0x7F).contains(&b));
    let raw = password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit());
    if !(usual || raw || password.is_empty() && (open || hidden)) {
        return Err("The password needs 8 to 63 characters.");
    }
    Ok(Choice {
        name,
        password,
        hidden,
    })
}

/// Decodes a form value.
fn decode(value: &[u8]) -> String {
    let mut bytes = Vec::new();
    let mut rest = value;
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        let hex = |b: u8| char::from(b).to_digit(16).map(|d| d as u8);
        bytes.push(match (first, after) {
            (b'+', _) => b' ',
            (b'%', [a, b, tail @ ..]) if let (Some(a), Some(b)) = (hex(*a), hex(*b)) => {
                rest = tail;
                a << 4 | b
            }
            _ => first,
        });
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Anybody nearby can choose a network's name, so it can't be trusted.
fn escape(text: &str) -> String {
    let mut safe = String::new();
    for letter in text.chars() {
        match letter {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\'' => safe.push_str("&#39;"),
            _ => safe.push(letter),
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found() -> Vec<Found> {
        let network = |name: &str, open| Found {
            name: name.into(),
            open,
        };
        vec![network("Home & <b>", false), network("Cafe", true)]
    }

    #[test]
    fn reads_the_form() {
        let sent = b"network=%3DHome+%26+%3Cb%3E&other=x&password=p%2Bss+w%25rd";
        let expected = Choice {
            name: "Home & <b>".into(),
            password: "p+ss w%rd".into(),
            hidden: false,
        };
        assert_eq!(choice(sent, &found()), Ok(expected));
        let hidden = choice(b"network=&other=Ca%C3%B1a&password=12345678", &[]).unwrap();
        assert_eq!((&*hidden.name, hidden.hidden), ("Caña", true));
        assert!(choice(b"network=%3DCafe&password=", &found()).is_ok());
    }

    #[test]
    fn refuses_impossible_choices() {
        for form in [
            "",
            "network=&other=&password=12345678",
            "network=%3DHome&password=",
            "network=%3DHome&password=1234567",
            "network=%3DHome&password=ma%C3%B1ana+ma%C3%B1ana",
            "network=%3Da%0Ab&password=12345678",
            &format!("network=%3D{}&password=12345678", "x".repeat(33)),
        ] {
            assert!(choice(form.as_bytes(), &found()).is_err(), "{form}");
        }
        assert_eq!(decode(b"%"), "%");
        assert_eq!(decode(b"%4"), "%4");
        assert_eq!(decode(b"%zz%41"), "%zzA");
    }

    #[test]
    fn network_names_cannot_add_html() {
        let page = Page {
            home: String::new(),
            found: found(),
            failed: None,
            choices: Mutex::new(channel().0),
        };
        let html = page.form(Some("<i>".into()));
        assert!(!html.contains("<b>") && !html.contains("<i>"));
        assert!(html.contains("value=\"=Home &amp; &lt;b&gt;\""));
    }
}
