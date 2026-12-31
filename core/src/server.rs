//! Serves the app's page to the device itself. The page is only served to who knows the address
//! with its key in it, so other programs and apps on the device don't get in.

use crate::app::{App, Problem};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("../page.html");
const ICON: &[u8] = include_bytes!("../icon.png");
const JSON: &str = "application/json; charset=utf-8";
const BIGGEST: u64 = 400_000_000;

pub fn random<const N: usize>() -> Result<[u8; N], Problem> {
    let mut out = [0; N];
    getrandom::fill(&mut out).map_err(|e| Problem::Wrong(format!("No random numbers: {e}")))?;
    Ok(out)
}

/// Compares in the same time wherever the difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

pub struct Server {
    pub port: u16,
    pub key: String,
}

impl Server {
    /// Starts serving. Port 0 takes any free one.
    pub fn start(app: Arc<App>, port: u16) -> std::io::Result<Server> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = listener.local_addr()?.port();
        let key = crate::hex(&random::<24>().map_err(|e| std::io::Error::other(e.to_string()))?);
        let secret: Arc<str> = key.as_str().into();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let (app, key) = (app.clone(), secret.clone());
                // Books with deeply nested parts need some room.
                let thread = std::thread::Builder::new().stack_size(16 << 20);
                let _ = thread.spawn(move || {
                    let _ = serve(&app, &key, stream);      // an error means that the page has gone
                });
            }
        });
        Ok(Server { port, key })
    }

    /// The address of the app's page.
    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}/?key={}", self.port, self.key)
    }
}

struct Asked {
    method: String,
    path: String,
    host: String,
    token: String,
    size: u64,
}

fn read_head(from: &mut impl BufRead) -> std::io::Result<Option<Asked>> {
    let mut head = from.take(64 << 10);
    let mut line = String::new();
    head.read_line(&mut line)?;
    let mut first = line.split_ascii_whitespace();
    let (Some(method), Some(path)) = (first.next(), first.next()) else { return Ok(None) };
    let mut asked =
        Asked { method: method.into(), path: path.into(), host: String::new(), token: String::new(), size: 0 };
    loop {
        let mut line = String::new();
        if head.read_line(&mut line)? == 0 {
            return Ok(None);        // cut off, or too long
        }
        let line = line.trim_end();
        if line.is_empty() {
            return Ok(Some(asked));
        }
        let Some((name, value)) = line.split_once(':') else { return Ok(None) };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => asked.host = value.into(),
            "x-token" => asked.token = value.into(),
            "content-length" => match value.parse() {
                Ok(size) => asked.size = size,
                Err(_) => return Ok(None),
            },
            _ => {}
        }
    }
}

fn serve(app: &App, key: &str, stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.set_nodelay(true)?;
    let mut from = BufReader::new(stream.try_clone()?);
    let Some(asked) = read_head(&mut from)? else { return Ok(()) };
    let mut to = stream;
    let mut reply = |status: u16, kind: &str, body: &[u8]| -> std::io::Result<()> {
        let head = format!(
            "HTTP/1.1 {status} {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
             X-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
            if status == 200 { "OK" } else { "Error" },
            body.len()
        );
        to.write_all(&[head.as_bytes(), body].concat())
    };
    let error = |text: &str| json!({ "error": text }).to_string();

    // Only this device's own page: not another site, whatever name it gives this address.
    let ours = matches!(asked.host.rsplit_once(':').map_or(asked.host.as_str(), |h| h.0), "127.0.0.1" | "localhost");
    if asked.method == "GET" {
        let (path, query) = asked.path.split_once('?').unwrap_or((&asked.path, ""));
        if ours && path == "/icon.png" {
            return reply(200, "image/png", ICON);
        }
        let given = query.split('&').find_map(|p| p.strip_prefix("key=")).unwrap_or("");
        if !ours || path != "/" || !same(given, key) {
            return reply(404, JSON, error("Not found").as_bytes());
        }
        let page = PAGE
            .replace("{{TOKEN}}", key)
            .replace("{{DEVICE}}", app.device.kind())
            .replace("{{VERSION}}", crate::VERSION);
        return reply(200, "text/html; charset=utf-8", page.as_bytes());
    }
    if asked.method != "POST" {
        return reply(404, JSON, error("Not found").as_bytes());
    }
    if !ours || !same(&asked.token, key) {
        // Closing with something unread can lose the answer.
        std::io::copy(&mut from.take(asked.size.min(1 << 20)), &mut std::io::sink())?;
        return reply(403, JSON, error("Close the app and open it again.").as_bytes());
    }
    if asked.size > BIGGEST {
        return reply(413, JSON, error("That file is too big.").as_bytes());
    }
    *crate::lock(&app.asked) = Instant::now();
    let mut body = Vec::new();
    if from.take(asked.size).read_to_end(&mut body)? as u64 != asked.size {
        return Ok(());
    }
    let action = asked.path.strip_prefix("/api/").unwrap_or("");
    let (status, answer) = answer(action, || {
        if action == "open_file" {
            return Some(app.open_file(body));
        }
        let q = if body.is_empty() { Ok(json!({})) } else { serde_json::from_slice::<Value>(&body) };
        match q {
            Ok(q) => app.answer(action, &q),
            Err(e) => Some(Err(Problem::Wrong(format!("The page sent no JSON: {e}")))),
        }
    });
    reply(status, JSON, answer.to_string().as_bytes())
}

/// Does what was asked for, crashes included. The status is one of HTTP's, and what isn't 200 comes with an error in
/// words for the person.
pub fn answer(action: &str, act: impl FnOnce() -> Option<Result<Value, Problem>>) -> (u16, Value) {
    let error = |text: &str| json!({ "error": text });
    let wrong = "Something went wrong. Try again.";
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(act)) {
        Ok(Some(Ok(answer))) => (200, answer),
        Ok(Some(Err(Problem::Tell(why)))) => (400, error(&why)),
        Ok(Some(Err(Problem::Wrong(why)))) => {
            crate::log::note(&format!("Crash: {action}: {why}"));
            (500, error(wrong))
        }
        Ok(None) => (404, error("Not found")),
        Err(_) => (500, error(wrong)),
    }
}
