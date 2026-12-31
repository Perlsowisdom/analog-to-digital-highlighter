//! Stands in for Zotero, Readwise, BookFusion and GitHub. Nothing here reaches the real ones.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const KEY: &str = "testkey0123456789";

pub struct Services {
    pub address: String,
    port: u16,
    path: PathBuf,
    pub annotations: Mutex<Vec<Value>>,
    /// Sign-ins that reached a place they shouldn't.
    pub leaks: Mutex<Vec<String>>,
    /// What was sent, by address.
    pub received: Mutex<Vec<(String, Value)>>,
    /// Changes to what was sent before.
    pub changed: Mutex<Vec<(String, Value)>>,
    pub release: Mutex<Value>,
}

type Reply = (u16, Vec<u8>, Vec<(&'static str, String)>);

impl Services {
    pub fn start(path: PathBuf) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let services = Arc::new(Services {
            address: format!("http://127.0.0.1:{port}"),
            port,
            path,
            annotations: Mutex::default(),
            leaks: Mutex::default(),
            received: Mutex::default(),
            changed: Mutex::default(),
            release: Mutex::new(json!({})),
        });
        let shared = services.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || shared.serve(stream));
            }
        });
        services
    }

    fn serve(&self, mut to: TcpStream) -> Option<()> {
        let mut from = BufReader::new(to.try_clone().ok()?);
        let mut first = String::new();
        from.read_line(&mut first).ok()?;
        let mut words = first.split_whitespace();
        let (method, path) = (words.next()?.to_owned(), words.next()?.to_owned());
        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            from.read_line(&mut line).ok()?;
            let Some((name, value)) = line.trim_end().split_once(':') else { break };
            headers.insert(name.to_lowercase(), value.trim().to_owned());
        }
        assert!(!headers.contains_key("transfer-encoding"), "a body without its size");
        let mut body = vec![0; headers.get("content-length").map_or(0, |n| n.parse().unwrap())];
        from.read_exact(&mut body).ok()?;
        let body = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap() };
        let (status, out, more) = self.answer(&method, &path, &headers, body);
        let mut head = format!("HTTP/1.1 {status} Whatever\r\nConnection: close\r\nZotero-Server-ID: S\r\n");
        if status != 204 {
            head += &format!("Content-Length: {}\r\n", out.len());
        }
        for (name, value) in more {
            head += &format!("{name}: {value}\r\n");
        }
        to.write_all(&[head.as_bytes(), b"\r\n", &out].concat()).ok()
    }

    fn answer(&self, method: &str, path: &str, headers: &HashMap<String, String>, body: Value) -> Reply {
        let header = |name: &str| headers.get(name).map_or("", String::as_str);
        let ok = |body: Value| -> Reply { (200, body.to_string().into_bytes(), vec![]) };
        let elsewhere = format!("http://localhost:{}/stored-file", self.port);
        if method == "POST" {
            self.received.lock().unwrap().push((path.to_owned(), body.clone()));
        }
        if method == "PATCH" {
            self.changed.lock().unwrap().push((path.to_owned(), body.clone()));
        }
        // Zotero, on the computer and online
        if path == "/stored-file" {
            if headers.contains_key("authorization") || headers.contains_key("zotero-api-key") {
                self.leaks.lock().unwrap().push(path.to_owned());
            }
            return (200, std::fs::read(&self.path).unwrap(), vec![]);
        }
        if path.starts_with("/users/5/") && header("zotero-api-key") != KEY {
            return (403, b"Forbidden".to_vec(), vec![]);
        }
        if path.starts_with("/users/5/") || path.starts_with("/api/users/0/") {
            let total = |rows: Vec<Value>| -> Reply {
                let count = rows.len().to_string();
                (200, Value::Array(rows).to_string().into_bytes(), vec![("Total-Results", count)])
            };
            if path.ends_with("/file") {
                return (302, vec![], vec![("Location", elsewhere)]);
            }
            if path.ends_with("/file/view/url") {
                let file = self.path.to_str().unwrap().replace('\\', "/");
                return (200, format!("file:///{}", file.trim_start_matches('/')).into_bytes(), vec![]);
            }
            let mut annotations = self.annotations.lock().unwrap();
            if path.contains("/children") {
                return total(annotations.iter().enumerate().map(|(i, a)| json!({"key": format!("NOTE{i}"), "version": 3, "data": a})).collect());
            }
            if method == "POST" {
                let sent = body.as_array().unwrap();
                for a in sent {
                    match a["key"].as_str().and_then(|k| k.strip_prefix("NOTE")) {
                        Some(i) => {
                            self.changed.lock().unwrap().push((path.to_owned(), a.clone()));
                            annotations[i.parse::<usize>().unwrap()]["annotationComment"] = a["annotationComment"].clone();
                        }
                        None => annotations.push(a.clone()),
                    }
                }
                let done: serde_json::Map<_, _> =
                    sent.iter().enumerate().map(|(i, a)| (i.to_string(), a.clone())).collect();
                return ok(json!({"successful": done, "failed": {}}));
            }
            return total(vec![if path.contains("itemType=attachment") {
                json!({"key": "EPUB0001", "data": {"key": "EPUB0001", "parentItem": "BOOK0001", "title": "file",
                                                   "contentType": "application/epub+zip"}})
            } else {
                json!({"key": "BOOK0001", "data": {"title": "Alice"}, "meta": {"creatorSummary": "Carroll"}})
            }]);
        }
        if path.ends_with("/releases/latest") {
            return ok(self.release.lock().unwrap().clone());
        }
        match path {
            "/keys/current" => ok(json!({"userID": 5, "access": {"user": {"library": true, "write": true}}})),
            "/api/local/authorize" => ok(json!({"key": KEY, "remember": true})),
            // Readwise
            "/api/v2/auth/" if header("authorization") == format!("Token {KEY}") => (204, vec![], vec![]),
            "/api/v2/auth/" => (401, vec![], vec![]),
            "/api/v2/highlights/" => ok(json!([{"id": 4, "modified_highlights": [8, 9]}])),
            "/api/v2/highlights/8/" => ok(json!({"id": 8, "text": "other words"})),
            "/api/v2/highlights/9/" => ok(json!({"id": 9, "text": super::PASSAGE})),
            _ if path.starts_with("/api/v3/list/") => ok(json!({"results": [], "nextPageCursor": null})),
            // BookFusion
            "/api/user/auth/device" => ok(json!({"device_code": "d", "user_code": "ABCD", "interval": 1})),
            "/api/user/auth/token" => ok(json!({"access_token": KEY})),
            "/api/user/books/77/download" => ok(json!({"url": elsewhere})),
            "/api/user/highlights" => (201, json!({"id": 1}).to_string().into_bytes(), vec![]),
            "/api/user/highlights/1" if method == "PATCH" => ok(json!({"id": 1})),
            _ => (404, b"Not found".to_vec(), vec![]),
        }
    }
}
