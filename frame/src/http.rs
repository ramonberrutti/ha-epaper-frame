//! Just enough of HTTPS for the few requests in SPEC.md. Each connection
//! carries one request.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustls::{ServerConnection, StreamOwned};
use serde_json::{Value, json};

use crate::picture::FILE_BYTES;
use crate::service::Service;

pub(crate) const MAX_CONNECTIONS: usize = 8;
const MAX_HEAD: usize = 8 * 1024;
/// Enough for a certificate.
const MAX_UNPAIRED_BODY: usize = 8 * 1024;
/// For a whole connection, so that a slow client can't hold it open.
const LIMIT: Duration = Duration::from_secs(30);

pub struct Request {
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
}

pub struct Response {
    pub status: u16,
    pub body: Value,
}

impl Response {
    pub fn ok(body: Value) -> Self {
        Self { status: 200, body }
    }

    pub fn error(status: u16, message: &str) -> Self {
        let body = json!({ "error": message });
        Self { status, body }
    }
}

pub fn serve(listener: TcpListener, service: Arc<Service>) {
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            // For example too many open files. Don't spin.
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        let Some(slot) = Slot::take(&open, MAX_CONNECTIONS) else {
            continue;
        };
        let service = service.clone();
        thread::spawn(move || {
            let _slot = slot;
            // Failures here are the other side's: a refused certificate, or a
            // connection that ended early.
            let _ = handle(stream, &service);
        });
    }
}

/// Frees a connection's place, even after a panic.
pub(crate) struct Slot(Arc<AtomicUsize>);

impl Slot {
    pub fn take(open: &Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        let slot = Self(open.clone());
        (open.fetch_add(1, Ordering::SeqCst) < limit).then_some(slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn handle(stream: TcpStream, service: &Service) -> io::Result<()> {
    let (config, access) = service.connection().map_err(io::Error::other)?;
    let connection = ServerConnection::new(config).map_err(io::Error::other)?;
    let mut tls = StreamOwned::new(connection, Timed::new(stream)?);
    let result = exchange(&mut tls, |request| service.answer(&access, request));
    // Close gently. Otherwise the other side can lose the answer, or the alert
    // that explains why its certificate was refused.
    tls.conn.send_close_notify();
    let _ = tls.conn.write_tls(&mut tls.sock);
    tls.sock.finish();
    result
}

fn exchange(
    stream: &mut (impl Read + Write),
    answer: impl FnOnce(&Request) -> Response,
) -> io::Result<()> {
    let response = match read_request(stream)? {
        Ok(request) => answer(&request),
        Err(refusal) => refusal,
    };
    let body = response.body.to_string();
    write!(
        stream,
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        response.status,
        reason(response.status),
        body.len(),
    )?;
    stream.flush()
}

/// The inner error is an answer for the other side.
pub(crate) fn read_request(stream: &mut impl Read) -> io::Result<Result<Request, Response>> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let n = stream.read(&mut buffer)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        data.extend_from_slice(&buffer[..n]);

        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut head = httparse::Request::new(&mut headers);
        let start = match head.parse(&data) {
            Ok(httparse::Status::Complete(start)) => start,
            Ok(httparse::Status::Partial) if data.len() < MAX_HEAD => continue,
            _ => return Ok(Err(Response::error(400, "invalid request"))),
        };
        let header = |name: &str| {
            head.headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case(name))
                .map(|h| h.value)
        };
        if header("transfer-encoding").is_some() {
            return Ok(Err(Response::error(400, "Content-Length is required")));
        }
        let length = match header("content-length") {
            None => Some(0),
            Some(value) => std::str::from_utf8(value)
                .ok()
                .and_then(|v| v.parse::<usize>().ok()),
        };
        let method = head.method.unwrap_or_default().to_owned();
        let path = head.path.unwrap_or_default().to_owned();
        let limit = if path == "/image" {
            FILE_BYTES
        } else {
            MAX_UNPAIRED_BODY
        };
        let Some(length) = length.filter(|&n| n <= limit) else {
            return Ok(Err(Response::error(400, "the body has the wrong size")));
        };

        let mut body = data.split_off(start);
        if body.len() > length {
            return Ok(Err(Response::error(400, "only one request at a time")));
        }
        let read = body.len();
        body.resize(length, 0);
        stream.read_exact(&mut body[read..])?;
        return Ok(Ok(Request { method, path, body }));
    }
}

pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        _ => "Internal Server Error",
    }
}

/// A connection with a limit on its whole life, not just on each read.
pub(crate) struct Timed {
    stream: TcpStream,
    until: Instant,
}

impl Timed {
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            until: Instant::now() + LIMIT,
        })
    }

    fn left(&self) -> io::Result<Option<Duration>> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(Some(left))
    }

    /// Says that nothing more is coming, then waits for the other side to close.
    pub fn finish(&mut self) {
        self.until = self.until.min(Instant::now() + Duration::from_secs(2));
        let _ = self.stream.shutdown(Shutdown::Write);
        let mut ignored = [0; 1024];
        while matches!(self.read(&mut ignored), Ok(n) if n > 0) {}
    }
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(self.left()?)?;
        self.stream.read(buffer)
    }
}

impl Write for Timed {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(self.left()?)?;
        self.stream.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(request: &str) -> io::Result<Result<Request, Response>> {
        read_request(&mut request.as_bytes())
    }

    fn status(request: &str) -> u16 {
        parse(request).unwrap().err().map_or(200, |r| r.status)
    }

    #[test]
    fn reads_a_request() {
        let request = parse("PUT /x HTTP/1.1\r\ncontent-LENGTH: 3\r\n\r\nabc")
            .unwrap()
            .ok()
            .unwrap();
        assert_eq!((&*request.method, &*request.path), ("PUT", "/x"));
        assert_eq!(request.body, b"abc");
    }

    #[test]
    fn refuses_strange_requests() {
        assert_eq!(status("GET /info HTTP/1.1\r\n\r\n"), 200);
        assert_eq!(status("nonsense\r\n\r\n"), 400);
        for length in ["-1", "x", "8193", "99999999999999999999999"] {
            let request = format!("POST / HTTP/1.1\r\nContent-Length: {length}\r\n\r\n");
            assert_eq!(status(&request), 400, "{length}");
        }
        let chunked = "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        assert_eq!(status(chunked), 400);
        let endless = format!("GET /{} HTTP/1.1", "x".repeat(20_000));
        assert_eq!(status(&endless), 400);
        assert!(parse("GET / HT").is_err(), "ended early");
        assert!(parse("PUT / HTTP/1.1\r\nContent-Length: 3\r\n\r\nab").is_err());
    }
}
