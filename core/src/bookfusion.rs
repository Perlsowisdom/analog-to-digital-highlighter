//! BookFusion, the way its KOReader plugin talks to it.

use crate::app::{problem, Device, Item, Problem, Rows, Sent, COLOR};
use crate::matcher::{Book, Kind};
use crate::net::{host, reach, string, Answer};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

const DEVICE_PAGE: &str = "https://www.bookfusion.com/device";

pub struct BookFusion {
    pub device: Arc<dyn Device>,
    pub address: String,
    /// Of a sign-in under way.
    pub code: Mutex<Option<String>>,
}

/// The books in an answer, which has them in a list or in a list within an object.
fn listed(got: Value) -> Vec<Value> {
    match got {
        Value::Array(rows) => rows,
        Value::Object(map) => map
            .into_iter()
            .find_map(|(_, v)| match v {
                Value::Array(rows) => Some(rows),
                _ => None,
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// A number or text, as text.
fn id(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

impl BookFusion {
    fn call(&self, path: &str, body: &Value, signed: bool) -> Result<Answer, Problem> {
        self.ask("POST", path, body, signed)
    }

    fn ask(&self, method: &str, path: &str, body: &Value, signed: bool) -> Result<Answer, Problem> {
        let mut headers = vec![("Accept", "application/json; api_version=10")];
        let sign_in;
        if signed {
            let token = self.device.secret("bookfusion").ok_or_else(|| problem("BookFusion isn't connected yet."))?;
            sign_in = format!("Bearer {token}");
            headers.push(("Authorization", &sign_in));
        }
        let answer = reach("BookFusion", method, &format!("{}{path}", self.address), &headers, Some(body), 30)?;
        if signed && answer.status == 401 {
            self.device.keep("bookfusion", None);
            return Err(problem("BookFusion signed this app out. Connect it again."));
        }
        Ok(answer)
    }

    pub fn begin(&self) -> Result<Value, Problem> {
        let answer = self.call("/api/user/auth/device", &json!({"client_id": "koreader"}), false)?;
        if answer.status != 200 {
            return Err(problem(format!("BookFusion didn't start a sign-in ({}: {})", answer.status, answer.said())));
        }
        let got = answer.json()?;
        *crate::lock(&self.code) = Some(string(&got["device_code"]));
        let link = got["verification_uri"].as_str().unwrap_or(DEVICE_PAGE);
        let theirs = host(link) == "bookfusion.com" || host(link).ends_with(".bookfusion.com");
        let link = if link.starts_with("https://") && theirs { link } else { DEVICE_PAGE };
        Ok(json!({"code": got["user_code"], "link": link, "every": got["interval"].as_u64().unwrap_or(5).max(3)}))
    }

    pub fn poll(&self) -> Result<Value, Problem> {
        let Some(code) = crate::lock(&self.code).clone() else {
            return Err(problem("Start the BookFusion sign-in again."));
        };
        let ask = json!({"grant_type": "urn:ietf:params:oauth:grant-type:device_code", "client_id": "koreader",
                         "device_code": code});
        let Ok(got) = self.call("/api/user/auth/token", &ask, false)?.json() else {
            return Ok(json!({"waiting": true}));
        };
        if let Some(token) = got["access_token"].as_str().filter(|t| !t.is_empty()) {
            self.device.keep("bookfusion", Some(token));
            *crate::lock(&self.code) = None;
            return Ok(json!({"waiting": false}));
        }
        if matches!(got["error"].as_str(), Some("authorization_pending" | "slow_down")) {
            return Ok(json!({"waiting": true}));
        }
        *crate::lock(&self.code) = None;
        Err(problem("BookFusion didn't approve the sign-in. Start it again."))
    }

    pub fn books(&self) -> Result<Vec<Value>, Problem> {
        let (mut out, mut seen) = (Vec::new(), HashSet::new());
        for page in 1..60 {
            let ask = json!({"page": page, "per_page": 100, "sort": "added_at-desc"});
            let answer = self.call("/api/user/books/search", &ask, true)?;
            if !matches!(answer.status, 200 | 201) {
                return Err(problem(format!("BookFusion answered {}: {}", answer.status, answer.said())));
            }
            let before = out.len();
            for b in listed(answer.json()?) {
                if !seen.insert(id(&b["id"])) {
                    continue;
                }
                let authors = b["authors"].as_array().into_iter().flatten();
                let names = authors.map(|a| if a.is_object() { string(&a["name"]) } else { id(a) });
                let title = b["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("Untitled");
                out.push(json!({"id": id(&b["id"]), "title": title,
                                "author": names.filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", "),
                                "format": string(&b["format"]).to_uppercase()}));
            }
            if out.len() == before {
                break;
            }
        }
        out.sort_by_cached_key(|b| string(&b["title"]).to_lowercase());
        Ok(out)
    }

    fn number(book_id: &str) -> Result<u64, Problem> {
        book_id.parse().map_err(|_| Problem::Wrong(format!("Not a BookFusion book: {book_id}")))
    }

    pub fn read(&self, book_id: &str) -> Result<Vec<u8>, Problem> {
        let path = format!("/api/user/books/{}/download", Self::number(book_id)?);
        let answer = self.call(&path, &json!({}), true)?;
        let url = if matches!(answer.status, 200 | 201) { string(&answer.json()?["url"]) } else { String::new() };
        if url.is_empty() || !url.starts_with("https://") && self.address.starts_with("https://") {
            return Err(problem("BookFusion didn't share that book's file, so highlights can't be placed in it."));
        }
        // The file is on another host: the sign-in is not sent there.
        let answer = reach("BookFusion", "GET", &url, &[], None, 120)?;
        if answer.status != 200 {
            return Err(problem(format!("BookFusion's copy of the book didn't download ({}).", answer.status)));
        }
        Ok(answer.body)
    }

    fn renote(&self, highlight: &Value, note: &str) -> Result<&'static str, Problem> {
        if highlight.is_null() {
            return Ok("failed");
        }
        let answer = self.ask("PATCH", &format!("/api/user/highlights/{}", id(highlight)), &json!({"note": note}), true)?;
        if matches!(answer.status, 200 | 204) {
            return Ok("noted");
        }
        crate::log::note(&format!("BookFusion refused a note: {} {}", answer.status, answer.said()));
        Ok("failed")
    }

    pub fn send(&self, book_id: &str, book: &Book, items: &[Item], sent: &Sent) -> Result<Rows, Problem> {
        if !matches!(book.kind, Kind::Epub(_)) {
            return Err(problem("BookFusion only takes placed highlights for EPUB books, and this one is a PDF."));
        }
        let mut rows = Rows::new();
        for item in items {
            let quote = item.quote.clone();
            let Some(span) = book.locate(&quote, Some(item.near)) else {
                rows.push(("lost", quote));
                continue;
            };
            let key = Sent::key("bookfusion", book_id, &format!("{}:{}-{}", span.section, span.start, span.end));
            if sent.has(&key) {
                rows.push((if item.was.is_some() { self.renote(&sent.id(&key), &item.note)? } else { "already" }, quote));
                continue;
            }
            let mut body = json!({"book_id": Self::number(book_id)?, "color": COLOR, "quote_text": book.quote(&span)});
            if let Some(body) = body.as_object_mut() {
                body.extend(book.bookfusion(&span));
                if !item.note.is_empty() {
                    body.insert("note".into(), item.note.clone().into());
                }
            }
            let answer = self.call("/api/user/highlights", &body, true)?;
            if matches!(answer.status, 200 | 201) {
                sent.add(&key, answer.json().map_or(Value::Null, |a| a["id"].clone()), &quote);
                rows.push(("sent", quote));
            } else {
                crate::log::note(&format!("BookFusion refused a highlight: {} {}", answer.status, answer.said()));
                rows.push(("failed", quote));
            }
        }
        Ok(rows)
    }
}
