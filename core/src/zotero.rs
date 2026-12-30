//! Zotero: on a computer through its own local API (Zotero 10 or later), and on a phone through the
//! library on zotero.org, from where highlights reach the other devices when they sync.

use crate::app::{problem, Device, Item, Problem, Rows, COLOR};
use crate::matcher::Book;
use crate::net::{reach, request, string, unquote, Answer};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct Zotero {
    device: Arc<dyn Device>,
    address: String,
    online: bool,
    /// A key good for one write.
    once: Mutex<Option<String>>,
}

const KINDS: [&str; 2] = ["application/epub+zip", "application/pdf"];

/// The file a file: address stands for.
fn local_path(url: &str) -> PathBuf {
    let rest = url.trim().strip_prefix("file://").unwrap_or(url);
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = unquote(path);
    if cfg!(windows) {
        let bytes = path.as_bytes();
        let drive = bytes.len() > 2 && bytes[1].is_ascii_alphabetic() && matches!(bytes[2], b':' | b'|');
        let name = if drive { format!("{}:{}", &path[1..2], &path[3..]) } else { path };
        let name = if host.is_empty() || host == "localhost" { name } else { format!("//{host}{name}") };
        return name.replace('/', "\\").into();
    }
    path.into()
}

/// Zotero stores some files zipped. The book inside, or the file as it is.
fn unpacked(data: Vec<u8>) -> Vec<u8> {
    let inside = || {
        let mut zip = zip::ZipArchive::new(Cursor::new(&data)).ok()?;
        let names: Vec<String> = zip.file_names().flatten().map(|n| n.into_owned()).collect();
        let is_book = |n: &&String| [".epub", ".pdf"].iter().any(|e| n.to_lowercase().ends_with(e));
        let books: Vec<&String> = names.iter().filter(is_book).collect();
        if books.len() != 1 || names.iter().any(|n| n == "META-INF/container.xml") {
            return None;
        }
        let mut out = Vec::new();
        zip.by_name(books[0]).ok()?.take(400_000_000).read_to_end(&mut out).ok()?;
        Some(out)
    };
    inside().unwrap_or(data)
}

impl Zotero {
    pub fn new(device: Arc<dyn Device>, local: &str, on_the_web: &str) -> Self {
        let online = device.kind() == "phone";
        Zotero { device, address: if online { on_the_web } else { local }.into(), online, once: Mutex::new(None) }
    }

    pub fn secret_name(&self) -> &'static str {
        if self.online { "zotero-online" } else { "zotero" }
    }

    /// The number of the library and the key to it, online.
    fn signed(&self) -> Result<(String, String), Problem> {
        let kept = self.device.secret("zotero-online").unwrap_or_default();
        match kept.split_once(':') {
            Some((user, key)) if !key.is_empty() => Ok((user.into(), key.into())),
            _ => Err(problem("Zotero isn't connected yet.")),
        }
    }

    /// path: within the library.
    fn call(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Value>, seconds: u64)
        -> Result<Answer, Problem> {
        if !self.online {
            let path = format!("/api/users/0{path}");
            return self.local(method, &path, headers, body, seconds);
        }
        let (user, key) = self.signed()?;
        let mut all = vec![("Zotero-API-Version", "3"), ("Zotero-API-Key", key.as_str())];
        all.extend(headers);
        let url = format!("{}/users/{user}{path}", self.address);
        let mut tries = 0;
        let answer = loop {
            let answer = reach("Zotero", method, &url, &all, body, seconds)?;
            tries += 1;
            if tries == 3 || !matches!(answer.status, 429 | 503) {
                break answer;
            }
            answer.wait(5, 30);
        };
        if answer.status == 403 {
            return Err(problem("Zotero didn't accept the key. Connect Zotero again."));
        }
        Ok(answer)
    }

    fn local(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Value>, seconds: u64)
        -> Result<Answer, Problem> {
        let mut all = vec![("Zotero-API-Version", "3")];
        all.extend(headers);
        let answer = request(method, &format!("{}{path}", self.address), &all, body, seconds)
            .map_err(|_| problem("Zotero isn't open. Start Zotero and try again."))?;
        if answer.status == 403 && String::from_utf8_lossy(&answer.body).contains("not enabled") {
            return Err(problem(
                "Zotero isn't letting other apps in. In Zotero, open Settings, then Advanced, and tick “Allow other \
                 applications on this computer to communicate with Zotero”.",
            ));
        }
        Ok(answer)
    }

    fn all(&self, path: &str) -> Result<Vec<Value>, Problem> {
        let mut out: Vec<Value> = Vec::new();
        loop {
            let page = if self.online {
                let join = if path.contains('?') { '&' } else { '?' };
                format!("{path}{join}limit=100&start={}", out.len())
            } else {
                path.to_owned()
            };
            let answer = self.call("GET", &page, &[], None, 60)?;
            if answer.status != 200 {
                return Err(problem(format!("Zotero answered {}: {}", answer.status, answer.said())));
            }
            let Value::Array(fresh) = answer.json()? else { return Ok(out) };
            let count = fresh.len();
            out.extend(fresh);
            if !self.online || count == 0 || out.len() >= answer.header("Total-Results").parse().unwrap_or(0) {
                return Ok(out);
            }
        }
    }

    pub fn ready(&self) -> Value {
        if self.online {
            return json!({"ready": self.device.secret("zotero-online").is_some(), "online": true});
        }
        match self.local("GET", "/api/", &[], None, 4) {
            Ok(_) => json!({"ready": true}),
            Err(why) => json!({"ready": false, "why": why.to_string()}),
        }
    }

    pub fn connect(&self, key: &str) -> Result<(), Problem> {
        if !(10..=64).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(problem("That isn't a Zotero key. Copy the whole key from zotero.org."));
        }
        let headers = [("Zotero-API-Version", "3"), ("Zotero-API-Key", key)];
        let answer = reach("Zotero", "GET", &format!("{}/keys/current", self.address), &headers, None, 30)?;
        if answer.status != 200 {
            return Err(problem("Zotero didn't accept that key. Make a new one and copy it again."));
        }
        let got = answer.json()?;
        let mine = &got["access"]["user"];
        if mine["library"] != true || mine["write"] != true {
            return Err(problem(
                "That key can't add highlights. Make one with “Allow library access” and “Allow write access” ticked.",
            ));
        }
        self.device.keep("zotero-online", Some(&format!("{}:{key}", got["userID"].to_string().trim_matches('"'))));
        Ok(())
    }

    pub fn books(&self) -> Result<Vec<Value>, Problem> {
        let mut files = self.all("/items?itemType=attachment")?;
        files.retain(|f| f["data"]["contentType"].as_str().is_some_and(|t| KINDS.contains(&t)));
        let tops = if self.online {
            let mut keys: Vec<&str> = files.iter().filter_map(|f| f["data"]["parentItem"].as_str()).collect();
            keys.sort();
            keys.dedup();
            let mut tops = Vec::new();
            for part in keys.chunks(50) {
                tops.extend(self.all(&format!("/items?itemKey={}", part.join(",")))?);
            }
            tops
        } else {
            self.all("/items/top")?
        };
        let mut out: Vec<Value> = files
            .iter()
            .map(|f| {
                let f = &f["data"];
                let parent = tops.iter().rfind(|t| t["key"] == f["parentItem"]).unwrap_or(&Value::Null);
                let titles = [&parent["data"]["title"], &f["title"], &f["filename"]];
                let title = titles.iter().find_map(|t| t.as_str().filter(|t| !t.is_empty())).unwrap_or("Untitled");
                json!({"id": f["key"], "title": title, "author": string(&parent["meta"]["creatorSummary"]),
                       "format": if f["contentType"] == KINDS[0] { "EPUB" } else { "PDF" }})
            })
            .collect();
        out.sort_by_cached_key(|b| (string(&b["title"]).to_lowercase(), string(&b["format"])));
        Ok(out)
    }

    pub fn read(&self, key: &str) -> Result<Vec<u8>, Problem> {
        if self.online {
            return self.download(key);
        }
        let answer = self.call("GET", &format!("/items/{key}/file/view/url"), &[], None, 60)?;
        if answer.status != 200 {
            return Err(problem("Zotero can't find that book's file on this computer."));
        }
        let path = local_path(&String::from_utf8_lossy(&answer.body));
        std::fs::read(&path).map_err(|_| {
            problem(format!("Zotero links to a file that isn't on this computer: {}", path.display()))
        })
    }

    fn download(&self, key: &str) -> Result<Vec<u8>, Problem> {
        let mut answer = self.call("GET", &format!("/items/{key}/file"), &[], None, 180)?;
        if matches!(answer.status, 301 | 302 | 303 | 307) {
            let link = answer.header("Location").to_owned();
            if !link.starts_with("https://") && self.address.starts_with("https://") {
                return Err(problem("Zotero didn't share that book's file."));
            }
            // The file is on another host: the key is not sent there.
            answer = reach("Zotero", "GET", &link, &[], None, 180)?;
        }
        match answer.status {
            200 => {}
            404 => {
                return Err(problem(
                    "That book's file isn't in Zotero's online storage, so it can't be opened here. In Zotero on your \
                     computer, turn on file syncing under Settings, Sync, and sync once.",
                ))
            }
            status => return Err(problem(format!("Zotero's copy of the book didn't download ({status})."))),
        }
        let data = answer.body;
        let zipped = data.starts_with(b"PK") && data.get(30..38) != Some(b"mimetype");
        Ok(if zipped { unpacked(data) } else { data })
    }

    fn authorize(&self) -> Result<String, Problem> {
        let ask = json!({"appName": crate::NAME});
        let answer = self.local("POST", "/api/local/authorize", &[], Some(&ask), 180)?;
        match answer.status {
            200 => {}
            404 | 501 => return Err(problem("This needs Zotero 10 or later.")),
            _ => {
                return Err(problem("Zotero didn't give permission. Send again and choose “Always Allow” in Zotero."))
            }
        }
        let got = answer.json()?;
        let key = got["key"].as_str().ok_or_else(|| Problem::Wrong("Zotero gave no key".into()))?;
        if got["remember"] == true {
            self.device.keep("zotero", Some(key));
        } else {
            *crate::lock(&self.once) = Some(key.into());
        }
        Ok(key.into())
    }

    fn write(&self, items: &Value) -> Result<Value, Problem> {
        let answer = if self.online {
            let token = crate::hex(&crate::server::random::<16>()?);
            self.call("POST", "/items", &[("Zotero-Write-Token", &token)], Some(items), 60)?
        } else {
            let server = self.local("GET", "/api/", &[], None, 60)?.header("Zotero-Server-ID").to_owned();
            let kept = crate::lock(&self.once).take().or_else(|| self.device.secret("zotero"));
            let mut key = match kept {
                Some(key) => key,
                None => self.authorize()?,
            };
            let mut again = true;
            loop {
                *crate::lock(&self.once) = None;
                let headers = [("Zotero-API-Key", key.as_str()), ("Zotero-Server-ID", server.as_str())];
                let answer = self.call("POST", "/items", &headers, Some(items), 60)?;
                if answer.status != 401 || !again {
                    break answer;
                }
                again = false;
                self.device.keep("zotero", None);
                key = self.authorize()?;
            }
        };
        if answer.status != 200 {
            return Err(problem(format!("Zotero refused the highlights ({}: {})", answer.status, answer.said())));
        }
        let got = answer.json()?;
        for refused in got["failed"].as_object().into_iter().flat_map(|f| f.values()) {
            crate::log::note(&format!("Zotero refused a highlight: {} {}", refused["code"], refused["message"]));
        }
        Ok(got)
    }

    pub fn send(&self, book_id: &str, book: &Book, items: &[Item]) -> Result<Rows, Problem> {
        let mut rows = Rows::new();
        let mut new: Vec<(usize, Value)> = Vec::new();
        let children = self.all(&format!("/items/{book_id}/children"))?;
        let mut there: HashMap<String, Value> = children
            .into_iter()
            .filter(|c| c["data"]["itemType"] == "annotation")
            .map(|c| (string(&c["data"]["annotationPosition"]), c))
            .collect();
        for item in items {
            let Some(span) = book.locate(&item.quote, Some(item.near)) else {
                rows.push(("lost", item.quote.clone()));
                continue;
            };
            let place = book.zotero(&span).map_err(problem)?;
            let at = string(&place["annotationPosition"]);
            if let Some(old) = there.get(&at) {
                let now = string(&old["data"]["annotationComment"]);
                let Some(was) = item.was.as_ref().filter(|_| now != item.note && !old["key"].is_null()) else {
                    rows.push(("already", item.quote.clone()));
                    continue;
                };
                // What was written in Zotero itself stays.
                let own = !now.is_empty() && now != *was;
                let note = if own && now.contains(&item.note) {
                    now
                } else if own {
                    format!("{now}\n{}", item.note)
                } else {
                    item.note.clone()
                };
                let changed = json!({"key": old["key"], "version": old["version"], "annotationComment": note});
                let done = self.write(&json!([changed]))?;
                let refused = done["failed"].as_object().is_some_and(|f| !f.is_empty());
                rows.push((if refused { "failed" } else { "noted" }, item.quote.clone()));
                continue;
            }
            there.insert(at, Value::Null);
            rows.push(("failed", item.quote.clone()));
            let mut annotation = json!({"itemType": "annotation", "parentItem": book_id, "annotationType": "highlight",
                "annotationText": book.quote(&span), "annotationComment": item.note, "annotationColor": COLOR, "tags": []});
            if let Some(annotation) = annotation.as_object_mut() {
                annotation.extend(place);
            }
            new.push((rows.len() - 1, annotation));
        }
        for part in new.chunks(50) {
            let done = self.write(&part.iter().map(|(_, item)| item.clone()).collect())?;
            for (n, (row, item)) in part.iter().enumerate() {
                let n = n.to_string();
                if !done["successful"][&n].is_null() || !done["success"][&n].is_null() {
                    rows[*row] = ("sent", string(&item["annotationText"]));
                }
            }
        }
        Ok(rows)
    }
}
