//! What the app's page can ask for.

use crate::bookfusion::BookFusion;
use crate::calibre::Calibre;
use crate::matcher::{match_scans, Book};
use crate::net::{latest, string, Addresses};
use crate::pen::{Link, Pen};
use crate::readwise::Readwise;
use crate::zotero::Zotero;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const COLOR: &str = "#ffd400";

/// What the app needs from the computer or phone it runs on.
pub trait Device: Send + Sync {
    /// computer or phone
    fn kind(&self) -> &'static str;
    /// For the app's own files.
    fn folder(&self) -> PathBuf;
    /// Installed from a store, which brings its own updates.
    fn store(&self) -> bool {
        false
    }
    /// The Bluetooth connection.
    fn link(&self, pen: &Arc<Pen>) -> Box<dyn Link>;
    fn secret(&self, name: &str) -> Option<String>;
    /// None forgets it.
    fn keep(&self, name: &str, value: Option<&str>);
    /// Brings the app's window to the front, if it has one of its own.
    fn show(&self) -> bool {
        false
    }
}

#[derive(Debug)]
pub enum Problem {
    /// Something to tell the person, in words they can act on.
    Tell(String),
    /// Something that shouldn't happen, for the notes.
    Wrong(String),
}

pub fn problem(text: impl Into<String>) -> Problem {
    Problem::Tell(text.into())
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let (Problem::Tell(text) | Problem::Wrong(text)) = self;
        f.write_str(text)
    }
}

/// A highlight to send.
pub struct Item {
    pub quote: String,
    /// How far into the book, from 0 to 1.
    pub near: f64,
    pub note: String,
    /// For a highlight that may be there already: its note as last sent, to be replaced by this one.
    pub was: Option<String>,
}

/// What became of each highlight: sent, noted (it was there and got its note), already, lost or failed.
pub type Rows = Vec<(&'static str, String)>;

fn digest(data: &[u8]) -> String {
    crate::hex(&Sha256::digest(data))
}

/// Writes a file so that it is either the old or the new one, whatever happens meanwhile.
pub fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let fresh = path.with_extension("new");
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    std::fs::write(&fresh, text)?;
    std::fs::rename(fresh, path)
}

/// What has been sent, so that nothing is sent twice.
pub struct Sent {
    path: PathBuf,
    log: Mutex<Map<String, Value>>,
}

impl Sent {
    fn new(folder: &Path) -> Self {
        let path = folder.join("sent.json");
        let kept = std::fs::read(&path).ok().and_then(|data| match serde_json::from_slice(&data) {
            Ok(Value::Object(log)) => Some(log),
            _ => {
                // Damaged: set aside, not written over.
                let _ = std::fs::rename(&path, path.with_extension("damaged"));
                None
            }
        });
        Sent { path, log: Mutex::new(kept.unwrap_or_default()) }
    }

    pub fn key(app: &str, book: &str, place: &str) -> String {
        format!("{app}:{book}:{}", &digest(place.as_bytes())[..20])
    }

    pub fn has(&self, key: &str) -> bool {
        crate::lock(&self.log).contains_key(key)
    }

    /// What the app calls the highlight, or null if it wasn't said.
    pub fn id(&self, key: &str) -> Value {
        crate::lock(&self.log).get(key).map_or(Value::Null, |kept| kept["id"].clone())
    }

    pub fn add(&self, key: &str, remote: Value, quote: &str) {
        let mut log = crate::lock(&self.log);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let quote: String = quote.chars().take(80).collect();
        log.insert(key.into(), json!({"id": remote, "quote": quote, "at": now}));
        let text = serde_json::to_string_pretty(&*log).unwrap_or_default();
        if let Err(e) = replace(&self.path, &text) {
            crate::log::note(&format!("What was sent wasn't written down: {e}"));
        }
    }
}

pub struct App {
    pub device: Arc<dyn Device>,
    pub pen: Arc<Pen>,
    zotero: Zotero,
    readwise: Readwise,
    bookfusion: BookFusion,
    calibre: Calibre,
    github: String,
    sent: Sent,
    settings: PathBuf,
    /// The last books, the newest last.
    opened: Mutex<Vec<(String, Arc<Book>)>>,
    lists: Mutex<HashMap<String, Value>>,
    busy: Mutex<()>,
    /// When the page last asked for something.
    pub asked: Mutex<Instant>,
}

fn wanted<'a>(q: &'a Value, name: &str) -> Result<&'a str, Problem> {
    q[name].as_str().ok_or_else(|| Problem::Wrong(format!("The page sent no {name}")))
}

impl App {
    pub fn new(device: Arc<dyn Device>, addresses: Addresses) -> Arc<Self> {
        let folder = device.folder();
        let pen = Pen::new(folder.join("pen"));
        let _ = pen.link.set(device.link(&pen));
        let settings = folder.join("settings.json");
        let kept: Value = std::fs::read(&settings).ok().and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default();
        if let Some(hand) = kept["hand"].as_str() {
            pen.set_hand(hand);
        }
        Arc::new(App {
            zotero: Zotero::new(device.clone(), &addresses.zotero, &addresses.zotero_online),
            readwise: Readwise { device: device.clone(), address: addresses.readwise },
            bookfusion: BookFusion { device: device.clone(), address: addresses.bookfusion, code: Mutex::new(None) },
            calibre: Calibre { device: device.clone() },
            github: addresses.github,
            sent: Sent::new(&folder),
            device,
            pen,
            settings,
            opened: Mutex::default(),
            lists: Mutex::default(),
            busy: Mutex::new(()),
            asked: Mutex::new(Instant::now()),
        })
    }

    fn known(&self, name: &str) -> Option<Arc<Book>> {
        crate::lock(&self.opened).iter().find(|b| b.0 == name).map(|b| b.1.clone())
    }

    /// data: the file, or None to fetch it.
    fn open(&self, source: &str, book_id: &str, data: Option<Vec<u8>>) -> Result<Arc<Book>, Problem> {
        let name = format!("{source}:{book_id}");
        if let Some(book) = self.known(&name) {
            return Ok(book);
        }
        let data = match (data, source) {
            (Some(data), _) => data,
            (None, "zotero") => self.zotero.read(book_id)?,
            (None, "bookfusion") => self.bookfusion.read(book_id)?,
            (None, "calibre") => self.calibre.read(book_id)?,
            _ => return Err(problem("Choose the book file again.")),
        };
        let book = Arc::new(Book::open(data).map_err(problem)?);
        let mut opened = crate::lock(&self.opened);
        opened.retain(|b| b.0 != name);
        while opened.len() > 5 {
            opened.remove(0);
        }
        opened.push((name, book.clone()));
        Ok(book)
    }

    /// The book being scanned helps to settle what a scan says.
    fn reading(&self, book: &Arc<Book>) -> Value {
        let known = book.clone();
        self.pen.set_fits(Arc::new(move |text| known.candidates(text).first().map_or(0.0, |c| c.score)));
        json!({"title": book.title, "author": book.author, "kind": book.kind_name()})
    }

    pub fn open_file(&self, data: Vec<u8>) -> Result<Value, Problem> {
        let id = digest(&data)[..16].to_owned();
        let book = self.open("file", &id, Some(data))?;
        let mut out = self.reading(&book);
        out["id"] = id.into();
        Ok(out)
    }

    /// Does what the page asks for, or None if there is no such thing.
    pub fn answer(&self, action: &str, q: &Value) -> Option<Result<Value, Problem>> {
        let done = |r: Result<(), Problem>| r.map(|_| json!({}));
        Some(match action {
            "status" => Ok(json!({
                "calibre": self.calibre.ready(),
                "zotero": self.zotero.ready(),
                "readwise": {"ready": self.device.secret("readwise").is_some()},
                "bookfusion": {"ready": self.device.secret("bookfusion").is_some()},
            })),
            "update" => {
                let ending = if self.device.kind() == "phone" { ".apk" } else { "-Setup.exe" };
                let news = if self.device.store() { None } else { latest(&self.github, ending) };
                Ok(news.unwrap_or_else(|| json!({})))
            }
            "show" => {
                if !self.device.show() {
                    return None;
                }
                Ok(json!({}))
            }
            "books" => self.books(q),
            "open_from" => self.open_from(q),
            "match" => self.find(q),
            "send" => self.send(q),
            "connect_readwise" => done(wanted(q, "token").and_then(|t| self.readwise.connect(t.trim()))),
            "connect_zotero" => done(wanted(q, "token").and_then(|t| self.zotero.connect(t.trim())).map(|_| {
                crate::lock(&self.lists).remove("zotero");
            })),
            "connect_bookfusion" => self.bookfusion.begin(),
            "poll_bookfusion" => self.bookfusion.poll(),
            "disconnect" => done(self.disconnect(q)),
            "pen_status" => {
                let after = q["after"].as_u64().unwrap_or(0) as usize;
                Ok(self.pen.status(after, q["seen"].as_i64().unwrap_or(-1), q["wait"].as_f64().unwrap_or(0.0)))
            }
            "pen_start" => {
                self.pen.start();
                Ok(self.pen.status(0, -1, 0.0))
            }
            "pen_stop" => {
                self.pen.stop();
                Ok(self.pen.status(0, -1, 0.0))
            }
            "pen_hand" => done(self.hand(q)),
            "pen_recording" => Ok(self.pen.recording()),
            _ => return None,
        })
    }

    fn books(&self, q: &Value) -> Result<Value, Problem> {
        let source = wanted(q, "from")?;
        if q["again"] != true {
            if let Some(list) = crate::lock(&self.lists).get(source) {
                return Ok(list.clone());
            }
        }
        let list = Value::Array(match source {
            "zotero" => self.zotero.books()?,
            "readwise" => self.readwise.books()?,
            "bookfusion" => self.bookfusion.books()?,
            "calibre" => self.calibre.books()?,
            _ => return Err(Problem::Wrong(format!("No books from {source}"))),
        });
        crate::lock(&self.lists).insert(source.into(), list.clone());
        Ok(list)
    }

    fn open_from(&self, q: &Value) -> Result<Value, Problem> {
        let book = self.open(wanted(q, "from")?, wanted(q, "id")?, None)?;
        Ok(self.reading(&book))
    }

    fn find(&self, q: &Value) -> Result<Value, Problem> {
        let book = self.open(wanted(q, "from")?, wanted(q, "id")?, None)?;
        let text: String = wanted(q, "text")?.chars().take(200_000).collect();
        Ok(Value::Array(match_scans(&book, &text)))
    }

    fn send(&self, q: &Value) -> Result<Value, Problem> {
        let items: Vec<Item> = q["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|i| Item {
                quote: string(&i["quote"]),
                near: i["near"].as_f64().unwrap_or(0.0),
                note: i["note"].as_str().unwrap_or("").trim().into(),
                was: i["was"].as_str().map(|w| w.trim().into()),
            })
            .filter(|i| !i.quote.trim().is_empty())
            .collect();
        let (target, id) = (wanted(q, "to")?, q["id"].as_str().unwrap_or(""));
        let _one_at_a_time = crate::lock(&self.busy);
        let rows = match target {
            "zotero" => self.zotero.send(id, &*self.open("zotero", id, None)?, &items)?,
            "bookfusion" => self.bookfusion.send(id, &*self.open("bookfusion", id, None)?, &items, &self.sent)?,
            "calibre" => self.calibre.send(id, &*self.open("calibre", id, None)?, &items)?,
            "readwise" if !id.is_empty() => self.readwise.in_reader(id, &items, &self.sent)?,
            "readwise" => {
                let name = format!("{}:{}", wanted(q, "from")?, wanted(q, "from_id")?);
                let book = self.known(&name).ok_or_else(|| problem("Open the book again."))?;
                let author = q["author"].as_str().unwrap_or("");
                self.readwise.in_list(wanted(q, "title")?, author, &book, &items, &self.sent)?
            }
            _ => return Err(Problem::Wrong(format!("Can't send to {target}"))),
        };
        Ok(rows.into_iter().map(|(result, quote)| json!({"result": result, "quote": quote})).collect())
    }

    fn hand(&self, q: &Value) -> Result<(), Problem> {
        let hand = wanted(q, "hand")?;
        if matches!(hand, "left" | "right" | "auto") {
            self.pen.set_hand(hand);
            replace(&self.settings, &json!({"hand": hand}).to_string())
                .map_err(|e| Problem::Wrong(format!("The settings weren't written: {e}")))?;
        }
        Ok(())
    }

    fn disconnect(&self, q: &Value) -> Result<(), Problem> {
        let source = wanted(q, "from")?;
        let secret = match source {
            "zotero" => self.zotero.secret_name(),
            "readwise" => "readwise",
            "bookfusion" => "bookfusion",
            _ => return Ok(()),
        };
        self.device.keep(secret, None);
        crate::lock(&self.lists).remove(source);
        Ok(())
    }
}
