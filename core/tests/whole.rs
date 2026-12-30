//! Tests what the computer and the phone share, with real recordings of a pen.
//!
//! Needs the recognition's files first: python tools/get_model.py, and python tools/get_parts.py linux
//! (or windows). ADH_PARTS tests with the files of an installed app instead.

mod services;

use highlighter::app::{App, Device};
use highlighter::matcher::{match_scans, Book};
use highlighter::model::Model;
use highlighter::pen::{Link, Pen};
use highlighter::server::Server;
use highlighter::{newer, reader, text, use_pdf_library, Addresses, REPO, VERSION};
use serde_json::{json, Value};
use services::{Services, KEY};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, Weak};

const PASSAGE: &str =
    "twice she had peeped into the book her sister was reading, but it had no pictures or conversations in it, “and";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_owned()
}

fn data(name: &str) -> Vec<u8> {
    std::fs::read(root().join("tests/data").join(name)).unwrap()
}

/// The recognition and the PDF reader, once for all tests.
fn ready() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let windows = cfg!(windows);
        let installed = std::env::var_os("ADH_PARTS").map(PathBuf::from);
        let parts = installed.clone().unwrap_or(root().join("parts").join(if windows { "windows" } else { "linux" }));
        let model = std::fs::read(installed.unwrap_or(root().join("model")).join("recognise.onnx")).unwrap();
        let library = parts.join(if windows { "onnxruntime.dll" } else { "libonnxruntime.so" });
        reader::start(Model::new(&library, &model, 0));
        use_pdf_library(&parts.join(if windows { "pdfium.dll" } else { "libpdfium.so" }));
    });
}

struct Connected(Weak<Pen>);

impl Link for Connected {
    fn start(&self) {
        self.0.upgrade().unwrap().tell("connected", "");
    }

    fn stop(&self) {}
}

struct Pretend {
    kind: &'static str,
    folder: PathBuf,
    secrets: Mutex<HashMap<String, String>>,
}

impl Device for Pretend {
    fn kind(&self) -> &'static str {
        self.kind
    }

    fn folder(&self) -> PathBuf {
        self.folder.clone()
    }

    fn link(&self, pen: &Arc<Pen>) -> Box<dyn Link> {
        Box::new(Connected(Arc::downgrade(pen)))
    }

    fn secret(&self, name: &str) -> Option<String> {
        self.secrets.lock().unwrap().get(name).cloned()
    }

    fn keep(&self, name: &str, value: Option<&str>) {
        let mut secrets = self.secrets.lock().unwrap();
        match value {
            Some(value) => secrets.insert(name.into(), value.into()),
            None => secrets.remove(name),
        };
    }
}

struct Running {
    app: Arc<App>,
    server: Server,
    folder: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn new_folder() -> PathBuf {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let name = format!("adh-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

impl Running {
    /// Runs the app with stand-in services, or with none that answer.
    fn new(kind: &'static str, folder: PathBuf, services: Option<&Services>) -> Self {
        let at = || services.map_or("http://127.0.0.1:9".into(), |s| s.address.clone());
        let addresses =
            Addresses { zotero: at(), zotero_online: at(), readwise: at(), bookfusion: at(), github: at() };
        let device = Pretend { kind, folder: folder.clone(), secrets: Mutex::default() };
        let app = App::new(Arc::new(device), addresses);
        Running { server: Server::start(app.clone(), 0).unwrap(), app, folder }
    }

    fn fetch(&self, method: &str, path: &str, body: &[u8], token: &str, host: &str) -> (u16, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.server.port)).unwrap();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nX-Token: {token}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        stream.write_all(&[head.as_bytes(), body].concat()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let split = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        (std::str::from_utf8(&answer[9..12]).unwrap().parse().unwrap(), answer[split + 4..].to_vec())
    }

    fn try_ask(&self, action: &str, body: &[u8]) -> (u16, Value) {
        let (status, answer) = self.fetch("POST", &format!("/api/{action}"), body, &self.server.key, "127.0.0.1");
        (status, serde_json::from_slice(&answer).unwrap())
    }

    fn ask(&self, action: &str, q: Value) -> Value {
        let (status, answer) = self.try_ask(action, q.to_string().as_bytes());
        assert_eq!(status, 200, "{action}: {answer}");
        answer
    }
}

fn find(name: &str, scan: &str) -> (Book, Vec<Value>) {
    ready();
    let book = Book::open(data(name)).unwrap();
    let hits = match_scans(&book, scan);
    (book, hits)
}

fn position(book: &Book) -> Value {
    let fields = book.zotero(&book.locate(PASSAGE, None).unwrap()).unwrap();
    serde_json::from_str(fields["annotationPosition"].as_str().unwrap()).unwrap()
}

#[test]
fn both_hands() {
    ready();
    let folded = |t: &str| text::fold_text(t);
    for hand in ["left", "right"] {
        for how in [hand, "auto"] {
            let (read, _) = reader::words(&data(&format!("{hand}1.scan")), how, None).unwrap();
            assert_eq!(folded(&read), folded("twice she had peeped into the book"), "{hand} as {how}");
        }
    }
}

#[test]
fn broken_scan() {
    ready();
    let whole = data("left1.scan");
    let noise = [&b"\xff\xff\xff\x04\x00"[..], &[7; 900]].concat();
    for scan in [&whole[..60], &noise, &whole[..4]] {
        assert!(reader::words(scan, "left", None).is_err());
    }
}

#[test]
fn epub_place() {
    let (book, hits) = find("alice.epub", &PASSAGE.replace("peeped", "peepcd").replace("sister", "si ster"));
    assert_eq!(hits.len(), 1);
    assert_eq!((&hits[0]["status"], &hits[0]["places"][0]["quote"]), (&json!("found"), &json!(PASSAGE)));
    assert_eq!(hits[0]["lines"], json!([0]));
    let raw: String = book.sections[0].raw.iter().collect();
    let start = raw[..raw.find("twice").unwrap()].encode_utf16().count();
    let end = start + PASSAGE.encode_utf16().count();
    assert_eq!(position(&book)["value"], format!("epubcfi(/6/2!/4/2,/1:{start},/1:{end})"));
}

#[test]
fn pdf_place() {
    let (book, hits) = find("alice.pdf", PASSAGE);
    assert_eq!(hits[0]["status"], "found");
    let place = position(&book);
    assert_eq!(place["pageIndex"], 0);
    let rects = place["rects"].as_array().unwrap();
    assert!((2..=3).contains(&rects.len()), "{place}");
    for rect in rects {
        let [left, bottom, right, top] = [0, 1, 2, 3].map(|i| rect[i].as_f64().unwrap());
        assert!(40.0 <= left && left < right && right <= 381.0, "{place}");
        assert!(400.0 < bottom && bottom < top && top < 565.0, "{place}");
    }
}

/// The page removes a highlight by its lines, so each has to say which it came from.
#[test]
fn which_lines() {
    let (first, second) = PASSAGE.split_once(" but ").unwrap();
    let scans = format!("\n{first}\nbut {second}\n\npurple bananas sing at midnight in the harbour");
    let (_, hits) = find("alice.epub", &scans);
    let found: Vec<_> = hits.iter().map(|h| json!([h["status"], h["lines"]])).collect();
    assert_eq!(found, [json!(["found", [1, 2]]), json!(["missing", [4]])]);
}

#[test]
fn not_in_book() {
    let (_, hits) = find("alice.epub", "purple bananas sing at midnight in the harbour");
    assert_eq!(hits[0]["status"], "missing");
}

/// Only these are sent without a look.
#[test]
fn certain() {
    let sure = |scan: &str| find("alice.epub", scan).1.iter().all(|h| h["certain"] == true);
    assert!(sure(PASSAGE));
    // What the pen really made of it
    assert!(sure("twice she had peeped int he book\nher sister was reading, but t had no\npictures or conversation i it, “and"));
    assert!(!sure(&PASSAGE.replace("pictures or conversations in ", "")), "words are left out");
    assert!(!sure(&PASSAGE.replace("twice", "tvvioo")), "it may begin elsewhere");
    assert!(!sure(&format!("{PASSAGE} purple bananas sing at midnight in the harbour")), "a part is lost");
    assert!(!sure("Alice"), "it is in many places");
    assert!(!sure("purple bananas sing at midnight in the harbour"));
    ready();
    let twice = Book::from_html(&format!("<p>{PASSAGE}</p><p>{}</p>", PASSAGE.replace("sister", "brother")));
    assert_ne!(match_scans(&twice, PASSAGE)[0]["certain"], true, "another place is much like it");
}

fn results(rows: &Value) -> Vec<&str> {
    rows.as_array().unwrap().iter().map(|r| r["result"].as_str().unwrap()).collect()
}

fn whole_path(kind: &'static str) {
    ready();
    let services = Services::start(root().join("tests/data/alice.epub"));
    let app = Running::new(kind, new_folder(), Some(&services));
    if kind == "phone" {
        app.ask("connect_zotero", json!({"token": KEY}));
    }
    app.ask("connect_readwise", json!({"token": KEY}));
    app.ask("connect_bookfusion", json!({}));
    assert_eq!(app.ask("poll_bookfusion", json!({}))["waiting"], false);
    let book = app.ask("books", json!({"from": "zotero"}))[0].clone();
    assert_eq!((&book["title"], &book["format"]), (&json!("Alice"), &json!("EPUB")));
    app.ask("open_from", json!({"from": "zotero", "id": book["id"]}));
    app.ask("pen_start", json!({}));
    for n in 1..=3 {
        data(&format!("left{n}.scan")).chunks(20).for_each(|part| app.app.pen.take(part));
    }
    let mut news = json!({"version": -1, "read": 0});
    while news["read"].as_i64().unwrap() < 3 {
        news = app.ask("pen_status", json!({"seen": news["version"], "wait": 20}));
    }
    let lines: Vec<&str> = news["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap()).collect();
    let hits = app.ask("match", json!({"from": "zotero", "id": book["id"], "text": lines.join("\n")}));
    assert_eq!(hits.as_array().unwrap().len(), 1, "{hits}");
    let place = &hits[0]["places"][0];
    assert_eq!((&hits[0]["status"], &place["quote"]), (&json!("found"), &json!(PASSAGE)));

    let order = |to: &str, id: &Value| {
        json!({"to": to, "id": id, "from": "zotero", "from_id": book["id"], "title": "Alice",
               "items": [{"quote": place["quote"], "near": place["near"], "note": "a note"}]})
    };
    for (to, id) in [("zotero", &book["id"]), ("readwise", &json!("")), ("bookfusion", &json!("77"))] {
        assert_eq!(results(&app.ask("send", order(to, id))), ["sent"], "{to}");
        assert_eq!(results(&app.ask("send", order(to, id))), ["already"], "{to}");
    }
    {
        let annotations = services.annotations.lock().unwrap();
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0]["annotationText"], PASSAGE);
        assert_eq!(annotations[0]["annotationComment"], "a note");
    }
    assert!(services.leaks.lock().unwrap().is_empty());

    // To the letter what the app's earlier version, in Python, sent and wrote down as sent.
    let expected: Value = serde_json::from_slice(&data("sent.json")).unwrap();
    let posts: Vec<Value> = services.received.lock().unwrap().iter().map(|(path, body)| json!([path, body])).collect();
    assert_eq!(Value::Array(posts), expected["posts"][kind]);
    // A note written after the highlight was sent
    let renote = |to: &str, id: &Value, note: &str, was: &str| {
        let mut again = order(to, id);
        (again["items"][0]["note"], again["items"][0]["was"]) = (note.into(), was.into());
        assert_eq!(results(&app.ask("send", again)), ["noted"], "{to}");
        services.changed.lock().unwrap().pop().unwrap()
    };
    let (path, body) = renote("zotero", &book["id"], "a better note", "a note");
    assert_eq!((body["annotationComment"].as_str(), &body["version"]), (Some("a better note"), &json!(3)), "{path}");
    services.annotations.lock().unwrap()[0]["annotationComment"] = "written in Zotero".into();
    let (_, body) = renote("zotero", &book["id"], "mine", "a better note");
    assert_eq!(body["annotationComment"], "written in Zotero\nmine");
    assert_eq!(renote("readwise", &json!(""), "new", "a note"), ("/api/v2/highlights/9/".into(), json!({"note": "new"})));
    assert_eq!(renote("bookfusion", &json!("77"), "", "a note"), ("/api/user/highlights/1".into(), json!({"note": ""})));
    assert_eq!(services.annotations.lock().unwrap().len(), 1);

    let kept: Value = serde_json::from_slice(&std::fs::read(app.folder.join("sent.json")).unwrap()).unwrap();
    let mut keys: Vec<&String> = kept.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(json!(keys), expected["kept"]);
}

#[test]
fn computer() {
    whole_path("computer");
}

#[test]
fn phone() {
    whole_path("phone");
}

#[test]
fn new_version() {
    let services = Services::start(PathBuf::new());
    let at = format!("https://github.com/{REPO}/releases/download/v99.0.0/");
    let files = |at: &str| {
        ["A-99.0.0-Setup.exe", "A-99.0.0.apk"].map(|n| json!({"name": n, "browser_download_url": format!("{at}{n}")}))
    };
    for (kind, file) in [("computer", 0), ("phone", 1)] {
        let app = Running::new(kind, new_folder(), Some(&services));
        let told = |release: Value| {
            *services.release.lock().unwrap() = release;
            app.ask("update", json!({}))
        };
        let link = files(&at)[file]["browser_download_url"].clone();
        let newest = json!({"tag_name": "v99.0.0", "assets": files(&at)});
        assert_eq!(told(newest), json!({"version": "99.0.0", "link": link}));
        assert_eq!(told(json!({"tag_name": format!("v{VERSION}"), "assets": files(&at)})), json!({}));
        let elsewhere = files("https://elsewhere.example/");
        assert_eq!(told(json!({"tag_name": "v99.0.0", "assets": elsewhere})), json!({}));
        assert_eq!(told(json!({})), json!({}));
    }
    assert!(newer("v1.10.0", "1.9.9"));
}

#[test]
fn only_its_own_page_gets_in() {
    let app = Running::new("computer", new_folder(), None);
    let (key, here, page) = (app.server.key.as_str(), "127.0.0.1", format!("/?key={}", app.server.key));
    let status = |method, path: &str, token, host| app.fetch(method, path, b"{}", token, host).0;
    assert_eq!(status("GET", "/", "", here), 404);
    assert_eq!(status("GET", "/?key=wrong", "", here), 404);
    assert_eq!(status("GET", &page, "", "elsewhere.example"), 404);
    assert_eq!(status("GET", &page, "", here), 200);
    assert_eq!(status("POST", "/api/status", "", here), 403);
    assert_eq!(status("POST", "/api/status", key, "elsewhere.example"), 403);
    let shown = String::from_utf8(app.fetch("GET", &page, b"", "", here).1).unwrap();
    assert!(shown.contains(VERSION) && !shown.contains("{{"), "the page isn't filled in");
}

/// Reasons reach the person, and what the page can't have meant doesn't stop the app.
#[test]
fn says_what_is_wrong() {
    let app = Running::new("computer", new_folder(), None);
    let (status, answer) = app.try_ask("open_file", b"not a book");
    assert!(status == 400 && !answer["error"].as_str().unwrap().is_empty(), "{answer}");
    assert_eq!(app.try_ask("match", b"{}").0, 500);
    assert_eq!(app.try_ask("match", b"[").0, 500);
    assert_eq!(app.try_ask("nothing", b"{}").0, 404);
    assert_eq!(app.try_ask("status", b"{}").0, 200);
}
