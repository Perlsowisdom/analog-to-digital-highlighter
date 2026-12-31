//! The app's window. egui draws it: no browser takes part.
//!
//! The screens follow core/page.html, which the phone shows. Whatever takes time runs in a thread of its own,
//! and hands a step back to the window when it is done.

use crate::look::{self, button, colors, field, group, heading, icon, say, small, soft, Button, Item, Kind, Rows, Sign};
use crate::look::{normal, strong, LARGE, MEDIUM, SMALL, TITLE};
use crate::works::{many, Book, Hit, Line, Service, Status, Work, PAUSE, SERVICES, SOURCES};
use eframe::egui::{self, vec2, Align, Context, CursorIcon, Frame, Id, Layout, Margin, Rect, ScrollArea, Ui, UiBuilder};
use highlighter::app::{replace, App};
use highlighter::{log::note, server};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const SITE: &str = "https://github.com/Perlsowisdom/analog-to-digital-highlighter/blob/main/";

type Step = Box<dyn FnOnce(&mut Main) + Send>;

/// Does things elsewhere, and brings the outcome back.
#[derive(Clone)]
struct Wire {
    app: Arc<App>,
    steps: mpsc::Sender<Step>,
    ctx: Context,
}

impl Wire {
    fn tell(&self, step: impl FnOnce(&mut Main) + Send + 'static) -> bool {
        let there = self.steps.send(Box::new(step)).is_ok();
        self.ctx.request_repaint();
        there
    }

    fn run<T: Send + 'static>(
        &self,
        act: impl FnOnce(&App) -> T + Send + 'static,
        then: impl FnOnce(&mut Main, T) + Send + 'static,
    ) {
        let wire = self.clone();
        // Books with deeply nested parts need some room.
        let thread = std::thread::Builder::new().stack_size(16 << 20);
        let _ = thread.spawn(move || {
            let out = act(&wire.app);
            wire.tell(move |main| then(main, out));
        });
    }

    fn ask(&self, action: &'static str, q: Value, then: impl FnOnce(&mut Main, Result<Value, String>) + Send + 'static) {
        self.run(move |app| ask(app, action, &q), then);
    }
}

fn settle((status, answer): (u16, Value)) -> Result<Value, String> {
    if status == 200 {
        return Ok(answer);
    }
    Err(answer["error"].as_str().unwrap_or("").to_owned())
}

fn ask(app: &App, action: &str, q: &Value) -> Result<Value, String> {
    settle(server::answer(action, || app.answer(action, q)))
}

/// Opens a page in whatever browser the person has chosen for the computer.
fn visit(link: &str) {
    let opened = if cfg!(windows) {
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", link]).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(link).spawn()
    };
    if let Err(e) = opened {
        note(&format!("The page {link} didn't open: {e}"));
    }
}

// ---- what the window knows ----

enum List {
    Loading,
    Here(Vec<Book>),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq)]
enum PenKind {
    /// The app connects to it.
    Air,
    /// It types its text like a keyboard.
    Types,
    /// It saves text files.
    Files,
}

const PEN_KINDS: [(PenKind, &str, &str, &str); 3] = [
    (PenKind::Air, "air", "Scanmarker Air", ""),
    (PenKind::Types, "types", "Pen that types", "Many C-Pens"),
    (PenKind::Files, "files", "Pen that saves files", "C-Pen Reader, Scanmarker Pro, IRISPen Reader"),
];

struct Pen {
    state: String,
    battery: Option<(u64, bool)>,
    why: String,
    scans: u64,
    hand: String,
    reading: bool,
}

impl Pen {
    fn read(v: &Value) -> Self {
        let text = |name: &str| v[name].as_str().unwrap_or("").to_owned();
        Pen {
            state: text("state"),
            battery: v["battery"]["level"].as_u64().map(|level| (level, v["battery"]["charging"] == true)),
            why: text("why"),
            scans: v["scans"].as_u64().unwrap_or(0),
            hand: text("hand"),
            reading: v["reading"] == true,
        }
    }

    fn low(&self) -> bool {
        self.state == "connected" && self.battery.is_some_and(|(level, charging)| level <= 15 && !charging)
    }

    fn words(&self) -> String {
        match (self.state.as_str(), self.battery) {
            ("connected", _) if self.reading => "Reading…".into(),
            ("connected", None) => "Pen connected".into(),
            ("connected", Some((level, _))) if self.low() => format!("Pen battery low, {level}%"),
            ("connected", Some((level, charging))) => {
                format!("Pen connected · {level}% battery{}", if charging { ", charging" } else { "" })
            }
            ("looking", _) => "Looking for your pen…".into(),
            _ => "Pen not connected".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Books,
    Book,
    Settings,
}

enum Sheet {
    Pen,
    Automatic,
    Place { hit: u64, at: usize },
    Note { hit: u64, text: String },
    Type { hit: Option<u64>, text: String, says: &'static str },
    Send,
    Target { service: Service, find: String },
    Sent,
    Connect { service: Service, key: String, says: String, busy: bool },
    /// The code, once BookFusion gave one, and its page.
    Code { code: Option<(String, String)>, says: String },
    Connected { service: Service, says: String },
}

/// What a sheet wants after it was drawn.
enum Next {
    Stay,
    Back,
    Open(Sheet),
    Replace(Sheet),
}

enum Act {
    Undo { work: String, hit: Box<Hit>, was: Vec<Line> },
    Details,
    Close,
    ChooseScans,
    SaveRecording,
}

struct Toast {
    text: String,
    label: &'static str,
    act: Act,
    until: Instant,
}

/// The computer's own window for files, to be opened over this one.
enum Dialog {
    Book,
    Scans,
    Recording(String),
}

pub struct Main {
    wire: Wire,
    steps: mpsc::Receiver<Step>,
    /// What is remembered, and where.
    kept: Map<String, Value>,
    kept_at: PathBuf,
    ready: Option<HashMap<Service, (bool, String)>>,
    lists: HashMap<Service, List>,
    waiters: HashMap<Service, Vec<Step>>,
    source: Service,
    find: String,
    opening: Option<String>,
    trouble: Option<(String, String)>,
    file_says: String,
    opening_file: bool,
    /// The last one opened comes last.
    works: Vec<Work>,
    current: Option<String>,
    /// Lines scanned before a book was chosen.
    waiting: Vec<String>,
    screen: Screen,
    sheets: Vec<Sheet>,
    /// The sheet was just opened, and its first field gets the focus.
    fresh_sheet: bool,
    /// It is drawn for the first time now.
    first: bool,
    pen: Pen,
    pen_kind: PenKind,
    pen_trouble: String,
    typed: String,
    typed_at: Option<Instant>,
    automatic: bool,
    toast: Option<Toast>,
    update: Option<(String, String)>,
    /// Only the newest BookFusion sign-in goes on waiting.
    sign_in: Arc<AtomicU64>,
    dialog: Option<Dialog>,
}

fn is_ready(ready: &Option<HashMap<Service, (bool, String)>>, service: Service) -> bool {
    ready.as_ref().is_some_and(|r| r.get(&service).is_some_and(|r| r.0))
}

impl Main {
    pub fn new(app: Arc<App>, ctx: Context) -> Self {
        look::set_up(&ctx);
        let kept_at = app.device.folder().join("window.json");
        let kept: Map<String, Value> =
            std::fs::read(&kept_at).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        let (sender, steps) = mpsc::channel();
        let wire = Wire { app, steps: sender, ctx };
        let kind = kept.get("penKind").and_then(Value::as_str);
        let main = Main {
            source: kept.get("source").and_then(|s| Service::of(s.as_str()?)).filter(|s| SOURCES.contains(s)).unwrap_or(Service::Zotero),
            pen_kind: PEN_KINDS.iter().find(|k| Some(k.1) == kind).map_or(PenKind::Air, |k| k.0),
            automatic: kept.get("sending").is_some_and(|s| s == "automatic"),
            kept,
            kept_at,
            steps,
            ready: None,
            lists: HashMap::new(),
            waiters: HashMap::new(),
            find: String::new(),
            opening: None,
            trouble: None,
            file_says: String::new(),
            opening_file: false,
            works: Vec::new(),
            current: None,
            waiting: Vec::new(),
            screen: Screen::Books,
            sheets: Vec::new(),
            fresh_sheet: false,
            first: false,
            pen: Pen::read(&json!({"state": "off", "hand": "left"})),
            pen_trouble: String::new(),
            typed: String::new(),
            typed_at: None,
            toast: None,
            update: None,
            sign_in: Arc::default(),
            dialog: None,
            wire,
        };
        main.check_apps(|_| {});
        main.wire.ask("update", json!({}), |main, news| {
            if let Ok(news) = news {
                let text = |name: &str| news[name].as_str().map(str::to_owned);
                main.update = text("version").zip(text("link"));
            }
        });
        if main.kept.get("pen").is_some_and(|on| on == true) {
            main.wire.app.pen.start();
        }
        main.watch_pen();
        main
    }

    fn keep(&mut self, name: &str, value: Value) {
        self.kept.insert(name.into(), value);
        if let Err(e) = replace(&self.kept_at, &Value::Object(self.kept.clone()).to_string()) {
            note(&format!("The window's settings weren't written: {e}"));
        }
    }

    fn watch_pen(&self) {
        let wire = self.wire.clone();
        std::thread::spawn(move || {
            let (mut read, mut seen) = (0, -1);
            loop {
                let news = wire.app.pen.status(read, seen, 20.0);
                read = news["read"].as_u64().unwrap_or(0) as usize;
                seen = news["version"].as_i64().unwrap_or(-1);
                if !wire.tell(move |main| main.pen_news(&news)) {
                    return;
                }
            }
        });
    }

    fn pen_news(&mut self, news: &Value) {
        self.pen = Pen::read(news);
        let lines = news["lines"].as_array().map_or(&[][..], |l| l);
        if let Some(last) = lines.last() {
            self.pen_trouble = last["why"].as_str().unwrap_or("").to_owned();
        }
        let texts: Vec<String> =
            lines.iter().filter_map(|l| l["text"].as_str()).filter(|t| !t.is_empty()).map(str::to_owned).collect();
        self.scanned(texts);
    }

    fn set_pen(&mut self, on: bool) {
        self.pen_trouble.clear();
        self.wire.ask(if on { "pen_start" } else { "pen_stop" }, json!({}), |main, done| {
            if let Err(why) = done {
                main.pen_trouble = why;
            }
        });
        self.keep("pen", on.into());
    }

    // ---- apps and their books ----

    fn is_ready(&self, service: Service) -> bool {
        is_ready(&self.ready, service)
    }

    fn why(&self, service: Service) -> String {
        self.ready.as_ref().and_then(|r| Some(r.get(&service)?.1.clone())).unwrap_or_default()
    }

    /// calibre isn't on every computer. Without it, the app only says so in the settings.
    fn absent(&self, service: Service) -> bool {
        service == Service::Calibre && self.ready.is_some() && !self.is_ready(service)
    }

    fn check_apps(&self, then: impl FnOnce(&mut Main) + Send + 'static) {
        self.wire.ask("status", json!({}), |main, status| {
            if let Ok(status) = status {
                let read = |s: Service| {
                    let v = &status[s.key()];
                    (s, (v["ready"] == true, v["why"].as_str().unwrap_or("").to_owned()))
                };
                main.ready = Some(SERVICES.into_iter().map(read).collect());
                if main.absent(main.source) {
                    main.source = Service::Zotero;
                }
            }
            then(main);
        });
    }

    /// Fetches the list of books, unless it is here or on its way. again: also then.
    fn load(&mut self, service: Service, again: bool, then: Option<Step>) {
        match self.lists.get(&service) {
            Some(List::Here(_)) if !again => {
                if let Some(then) = then {
                    then(self);
                }
                return;
            }
            Some(List::Loading) => {
                self.waiters.entry(service).or_default().extend(then);
                return;
            }
            _ => {}
        }
        self.lists.insert(service, List::Loading);
        self.waiters.entry(service).or_default().extend(then);
        self.wire.ask("books", json!({"from": service.key(), "again": again}), move |main, got| {
            let list = match got {
                Ok(got) => List::Here(got.as_array().into_iter().flatten().map(|b| Book::read(service.key(), b)).collect()),
                Err(why) => List::Failed(why),
            };
            main.lists.insert(service, list);
            for step in main.waiters.remove(&service).unwrap_or_default() {
                step(main);
            }
        });
    }

    fn open(&mut self, book: Book) {
        self.opening = Some(book.key());
        self.trouble = None;
        self.file_says.clear();
        self.wire.ask("open_from", json!({"from": book.from, "id": book.id}), move |main, done| {
            main.opening = None;
            match done {
                Ok(_) => main.opened(book),
                Err(why) => main.trouble = Some((book.key(), why)),
            }
        });
    }

    fn open_file(&mut self, path: PathBuf) {
        self.opening_file = true;
        self.file_says.clear();
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let act = move |app: &App| {
            let data = std::fs::read(&path).map_err(|e| format!("That file didn't open: {e}"))?;
            settle(server::answer("open_file", || Some(app.open_file(data))))
        };
        self.wire.run(act, move |main, got| {
            main.opening_file = false;
            match got {
                Ok(got) => {
                    let mut book = Book::read("file", &got);
                    book.format = got["kind"].as_str().unwrap_or("").to_uppercase();
                    if book.title.is_empty() {
                        book.title = name;
                    }
                    main.opened(book);
                }
                Err(why) => main.file_says = why,
            }
        });
    }

    fn opened(&mut self, book: Book) {
        let key = book.key();
        if book.from != "file" {
            self.keep("last", book.write());
        }
        let at = self.works.iter().position(|w| w.book.key() == key);
        let mut work = match at {
            Some(at) => self.works.remove(at),
            None => Work::new(book, self.kept.get(&format!("to:{key}")).unwrap_or(&Value::Null)),
        };
        let waiting = std::mem::take(&mut self.waiting);
        let some = !waiting.is_empty();
        work.add(waiting);
        self.works.push(work);
        self.current = Some(key.clone());
        self.screen = Screen::Book;
        if some {
            self.look(&key);
        }
    }

    // ---- lines and highlights ----

    fn work(&mut self, key: &str) -> Option<&mut Work> {
        self.works.iter_mut().find(|w| w.book.key() == key)
    }

    fn open_work(&self) -> Option<&Work> {
        let key = self.current.as_ref()?;
        self.works.iter().find(|w| w.book.key() == *key)
    }

    fn open_work_mut(&mut self) -> Option<&mut Work> {
        let key = self.current.clone()?;
        self.work(&key)
    }

    fn scanned(&mut self, texts: Vec<String>) {
        if texts.is_empty() {
            return;
        }
        match self.current.clone() {
            Some(key) => {
                if let Some(work) = self.work(&key) {
                    work.add(texts);
                }
                self.look(&key);
            }
            None => self.waiting.extend(texts),
        }
    }

    /// Finds the lines in the book. One search at a time for each book.
    fn look(&mut self, key: &str) {
        let Some(q) = self.work(key).and_then(Work::begin_search) else { return };
        let key = key.to_owned();
        self.wire.ask("match", q, move |main, found| {
            let more = main.work(&key).is_some_and(|w| w.end_search(found));
            main.send_soon(&key, PAUSE);
            if more {
                main.look(&key);
            }
        });
    }

    fn look_here(&mut self) {
        if let Some(key) = self.current.clone() {
            self.look(&key);
        }
    }

    fn remove(&mut self, id: u64) {
        let Some(work) = self.open_work_mut() else { return };
        let Some(hit) = work.hit(id).cloned() else { return };
        let was = work.remove(id);
        let act = Act::Undo { work: work.book.key(), hit: Box::new(hit), was };
        self.toast("Highlight removed.", "Undo", act);
    }

    fn add_scans(&mut self, path: PathBuf) {
        let Some(work) = self.open_work_mut() else { return };
        match std::fs::read(&path).map_err(|_| "That file didn't open.").and_then(|data| work.file(&data)) {
            Ok(()) => {
                if matches!(self.sheets.last(), Some(Sheet::Type { .. })) {
                    self.sheets.pop();
                }
                self.look_here();
            }
            Err(why) => self.toast(why, "Choose another", Act::ChooseScans),
        }
    }

    // ---- a pen that types ----

    /// Takes the pen's letters out of what the keyboard sent, wherever the focus is, unless a person writes there.
    fn take_typed(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        if self.pen_kind != PenKind::Types || ctx.text_edit_focused() {
            return;
        }
        let events = std::mem::take(&mut input.events);
        for event in events {
            // Space, Enter and Tab also work the buttons. They are the pen's only when they come right behind its letters.
            let amid = self.typed_at.is_some_and(|at| at.elapsed() < Duration::from_millis(300));
            let taken = match &event {
                egui::Event::Text(text) if text != " " || amid => Some(text.clone()),
                egui::Event::Paste(text) => Some(text.clone()),
                egui::Event::Key { key: egui::Key::Enter, pressed: true, .. } if amid => Some("\n".into()),
                egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } if amid && modifiers.is_none() => {
                    Some(" ".into())
                }
                egui::Event::Key { key: egui::Key::Space, .. } if amid => Some(String::new()),
                _ => None,
            };
            match taken {
                Some(text) => {
                    self.typed.push_str(&text);
                    self.typed_at = Some(Instant::now());
                }
                None => input.events.push(event),
            }
        }
        if self.typed.contains(['\n', '\r']) {
            self.end_typed();
        }
    }

    fn end_typed(&mut self) {
        let typed = std::mem::take(&mut self.typed);
        self.scanned(typed.split(['\r', '\n']).filter(|l| !l.trim().is_empty()).map(str::to_owned).collect());
    }

    // ---- sending ----

    fn remember_targets(&mut self, key: &str) {
        if let Some(targets) = self.work(key).map(|w| w.targets()) {
            self.keep(&format!("to:{key}"), targets);
        }
    }

    fn going(&self, work: &Work) -> Vec<(Service, String)> {
        let ready = SERVICES.into_iter().filter(|s| self.is_ready(*s));
        ready.filter_map(|s| Some((s, work.goes_to(s)?.to_owned()))).collect()
    }

    /// Settles where the highlights go in this app, if its books are here.
    fn aim(&mut self, key: &str, service: Service) {
        let Some(List::Here(all)) = self.lists.get(&service) else { return };
        if let Some(work) = self.works.iter_mut().find(|w| w.book.key() == key) {
            work.aim(service, all);
        }
    }

    fn start_sending(&mut self, key: &str, quiet: bool) {
        let Some(work) = self.works.iter().find(|w| w.book.key() == key) else { return };
        if !work.sending.as_ref().is_some_and(|s| s.busy) {
            let to = self.going(work);
            if let Some(work) = self.work(key) {
                work.begin_sending(to, quiet);
            }
            self.remember_targets(key);
            self.send_row(key, 0);
        }
    }

    fn send_row(&mut self, key: &str, n: usize) {
        let Some(work) = self.work(key) else { return };
        let key = key.to_owned();
        if let Some(order) = work.send_row(n) {
            self.wire.ask("send", order, move |main, got| {
                if let Some(work) = main.work(&key) {
                    work.row_sent(n, got);
                }
                main.send_row(&key, n + 1);
            });
            return;
        }
        work.all_sent();
        let Some(sending) = &work.sending else { return };
        let bad = sending.rows.iter().any(|r| r.error || !r.bad.is_empty());
        let names: Vec<&str> = sending.rows.iter().map(|r| r.service.name()).collect();
        let to = match names.split_last() {
            Some((last, [])) => last.to_string(),
            Some((last, [first])) => format!("{first} and {last}"),
            Some((last, rest)) => format!("{}, and {last}", rest.join(", ")),
            None => String::new(),
        };
        let text = if bad { "Some highlights weren't sent.".into() } else { format!("{} sent to {to}.", many(sending.count, "highlight")) };
        if self.current.as_ref() == Some(&key) && !matches!(self.sheets.last(), Some(Sheet::Sent)) {
            self.toast(&text, "Details", Act::Details);
        }
        self.send_notes(&key);
    }

    /// Notes written after their highlight was sent.
    fn send_notes(&mut self, key: &str) {
        let Some(work) = self.work(key) else { return };
        if work.noting || work.sending.as_ref().is_some_and(|s| s.busy) {
            return; // both look for notes again at their end
        }
        let Some((id, text, orders)) = work.waiting_note() else { return };
        work.noting = true;
        let key = key.to_owned();
        let act = move |app: &App| {
            let (mut bad, mut why) = (Vec::new(), String::new());
            for (service, order) in orders {
                match ask(app, "send", &order) {
                    Ok(got) if matches!(got[0]["result"].as_str(), Some("failed" | "lost")) => bad.push(service.name()),
                    Ok(_) => {}
                    Err(e) => {
                        bad.push(service.name());
                        why = format!(" {e}");
                    }
                }
            }
            (bad, why)
        };
        self.wire.run(act, move |main, (bad, why)| {
            if let Some(work) = main.work(&key) {
                work.noting = false;
                work.note_sent(id, text, bad.is_empty());
            }
            if main.current.as_ref() == Some(&key) {
                let text = if bad.is_empty() { "Note sent.".into() } else { format!("The note didn't reach {}.{why}", bad.join(" and ")) };
                main.toast(&text, "Close", Act::Close);
            }
            main.send_notes(&key);
        });
    }

    // Only what is certain is sent by itself, and only once the scanning pauses, because the next line can still
    // belong to the last highlight.

    fn set_automatic(&mut self, on: bool) {
        self.automatic = on;
        self.keep("sending", if on { "automatic" } else { "manual" }.into());
        let keys: Vec<String> = self.works.iter().map(|w| w.book.key()).collect();
        for key in keys {
            if let Some(work) = self.work(&key) {
                work.held.clear();
            }
            self.send_soon(&key, PAUSE);
        }
    }

    fn send_soon(&mut self, key: &str, seconds: u64) {
        let automatic = self.automatic;
        if let Some(work) = self.work(key) {
            let some = automatic && work.hits.iter().any(Hit::by_itself);
            work.send_at = some.then(|| Instant::now() + Duration::from_secs(seconds));
        }
    }

    fn has_to_wait(&self, key: &str) -> bool {
        let here = self.current.as_deref() == Some(key);
        let Some(work) = self.works.iter().find(|w| w.book.key() == key) else { return false };
        work.busy
            || work.sending.as_ref().is_some_and(|s| s.busy)
            || here && (!self.sheets.is_empty() || self.pen.reading || !self.typed.is_empty())
    }

    fn send_certain(&mut self, key: &str) {
        if self.has_to_wait(key) {
            return self.send_soon(key, 3);
        }
        self.lists.retain(|_, list| !matches!(list, List::Failed(_)));
        let key = key.to_owned();
        self.check_apps(move |main| main.send_certain_now(&key));
    }

    fn send_certain_now(&mut self, key: &str) {
        let (mut held, mut some) = (String::new(), false);
        for service in SERVICES {
            // An app that this book goes to has to be there, or its highlights would be marked as sent without it.
            if self.is_ready(service) {
                match self.lists.get(&service) {
                    Some(List::Here(_)) => self.aim(key, service),
                    Some(List::Failed(why)) => held = why.clone(),
                    _ => {
                        let key = key.to_owned();
                        return self.load(service, false, Some(Box::new(move |main| main.send_certain_now(&key))));
                    }
                }
                some = true;
            } else if self.work(key).is_some_and(|w| w.book.from == service.key() || w.goes_to(service).is_some()) {
                let why = self.why(service);
                held = if why.is_empty() { format!("{} isn't connected.", service.name()) } else { why };
                some = true;
            }
            if !held.is_empty() {
                break;
            }
        }
        let Some(work) = self.works.iter().find(|w| w.book.key() == key) else { return };
        if held.is_empty() && some && self.going(work).is_empty() {
            held = "Choose where to send the highlights of this book.".into();
        }
        if self.has_to_wait(key) {
            return self.send_soon(key, 3);
        }
        let go = self.automatic && held.is_empty() && some && work.hits.iter().any(Hit::by_itself);
        if let Some(work) = self.work(key) {
            work.held = if held.is_empty() { held } else { format!("Not sent. {held}") };
        }
        if go {
            self.start_sending(key, true);
        }
    }

    // ---- sheets and messages ----

    fn open_sheet(&mut self, sheet: Sheet) {
        self.sheets.push(sheet);
        self.fresh_sheet = true;
    }

    fn open_send(&mut self) {
        self.check_apps(|_| {});
        self.lists.retain(|_, list| !matches!(list, List::Failed(_)));
        self.open_sheet(Sheet::Send);
    }

    fn toast(&mut self, text: &str, label: &'static str, act: Act) {
        self.toast = Some(Toast { text: text.into(), label, act, until: Instant::now() + Duration::from_secs(8) });
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Undo { work, hit, was } => {
                if let Some(work) = self.work(&work) {
                    work.restore(*hit, was);
                }
                self.look(&work);
            }
            Act::Details => self.open_sheet(Sheet::Sent),
            Act::Close => {}
            Act::ChooseScans => self.dialog = Some(Dialog::Scans),
            Act::SaveRecording => self.save_recording(),
        }
    }

    fn save_recording(&mut self) {
        self.wire.ask("pen_recording", json!({}), |main, got| match got {
            Ok(got) => main.dialog = Some(Dialog::Recording(got.to_string())),
            Err(why) => main.toast(&format!("The recording wasn't saved. {why}"), "Try again", Act::SaveRecording),
        });
    }

    #[cfg(windows)]
    fn show_dialog(&mut self, frame: &eframe::Frame) {
        let Some(dialog) = self.dialog.take() else { return };
        let window = rfd::FileDialog::new().set_parent(frame);
        self.wire.run(
            move |_| match dialog {
                Dialog::Book => (dialog, window.add_filter("Books", &["epub", "pdf"]).pick_file()),
                Dialog::Scans => (dialog, window.add_filter("Text files", &["txt"]).pick_file()),
                Dialog::Recording(_) => (dialog, window.set_file_name("pen-recording.json").save_file()),
            },
            |main, (dialog, path)| {
                let Some(path) = path else { return };
                match dialog {
                    Dialog::Book => main.open_file(path),
                    Dialog::Scans => main.add_scans(path),
                    Dialog::Recording(text) => {
                        if let Err(e) = std::fs::write(path, text) {
                            main.toast(&format!("The recording wasn't saved. {e}"), "Try again", Act::SaveRecording);
                        }
                    }
                }
            },
        );
    }

    /// Only the Windows app is for people. Elsewhere this window is for trying things out.
    #[cfg(not(windows))]
    fn show_dialog(&mut self, _: &eframe::Frame) {
        let path = std::env::var_os("ADH_PICK").map(PathBuf::from);
        match (self.dialog.take(), path) {
            (Some(Dialog::Book), Some(path)) => self.open_file(path),
            (Some(Dialog::Scans), Some(path)) => self.add_scans(path),
            (Some(Dialog::Recording(text)), _) => note(&text),
            _ => {}
        }
    }
}

impl eframe::App for Main {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        self.take_typed(ctx, input);
    }

    /// Also runs while the window is minimised.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        while let Ok(step) = self.steps.try_recv() {
            step(self);
        }
        let now = Instant::now();
        // Pens don't agree on how a scan ends, so a line also ends when nothing comes for a second.
        if !self.typed.is_empty() && self.typed_at.is_some_and(|at| at.elapsed() >= Duration::from_secs(1)) {
            self.end_typed();
        }
        let due = |w: &&mut Work| w.send_at.is_some_and(|at| at <= now);
        let due: Vec<String> = self.works.iter_mut().filter(due).map(|w| (w.send_at = None, w.book.key()).1).collect();
        for key in due {
            self.send_certain(&key);
        }
        if self.toast.as_ref().is_some_and(|t| t.until <= now) {
            self.toast = None;
        }
        let typed = (!self.typed.is_empty()).then(|| self.typed_at.map(|at| at + Duration::from_secs(1))).flatten();
        let times = self.works.iter().filter_map(|w| w.send_at).chain(typed).chain(self.toast.as_ref().map(|t| t.until));
        if let Some(next) = times.min() {
            ctx.request_repaint_after(next.saturating_duration_since(now) + Duration::from_millis(10));
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let colors = colors(ui);
        let all = ui.max_rect();
        let wide = all.width() > 700.0;
        ui.painter().rect_filled(all, 0.0, colors.bg);
        let part = |ui: &mut Ui, name: &str, rect: Rect, margin: Margin, show: &mut dyn FnMut(&mut Ui)| {
            let mut inside = ui.new_child(UiBuilder::new().id_salt(name).max_rect(rect - margin));
            inside.set_clip_rect(rect);
            show(&mut inside);
        };
        if wide {
            let (left, right) = all.split_left_right_at_x(all.left() + (all.width() * 0.32).clamp(328.0, 360.0));
            ui.painter().rect_filled(left, 0.0, colors.panel);
            part(ui, "books", left, Margin { left: 16, right: 16, top: 24, bottom: 16 }, &mut |ui| self.books(ui, true));
            let margin = Margin { left: 32, right: 32, top: 20, bottom: 16 };
            if self.screen == Screen::Settings {
                part(ui, "settings", right, margin, &mut |ui| self.settings(ui));
            } else {
                part(ui, "book", right, margin, &mut |ui| self.book(ui, true));
            }
        } else {
            let margin = Margin::same(16);
            match self.screen {
                Screen::Books => part(ui, "books", all, margin, &mut |ui| self.books(ui, false)),
                Screen::Book => part(ui, "book", all, margin, &mut |ui| self.book(ui, false)),
                Screen::Settings => part(ui, "settings", all, margin, &mut |ui| self.settings(ui)),
            }
        }
        self.sheet(ui);
        self.message(ui);
        self.show_dialog(frame);
    }
}

// ---- screens ----

fn arrow(ui: &mut Ui) {
    let ink = colors(ui).muted;
    Sign::Go.show(ui, 18.0, ink);
}

/// Something that stands in the middle of the space there is.
fn centered(ui: &mut Ui, show: impl FnOnce(&mut Ui)) {
    let key = ui.scope_id().with("tall");
    let tall: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(200.0);
    ui.add_space(((ui.available_height() - tall) / 2.0).max(0.0));
    let shown = ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width().min(340.0));
        ui.spacing_mut().item_spacing.y = 12.0;
        show(ui);
    });
    let now = shown.response.rect.height();
    if (now - tall).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, now));
        ui.ctx().request_discard("the height of what is in the middle");
    }
}

impl Main {
    fn to_settings(&mut self) {
        self.check_apps(|_| {});
        self.screen = Screen::Settings;
    }

    fn books(&mut self, ui: &mut Ui, wide: bool) {
        let colors = colors(ui);
        look::bar(ui, |ui| {
            heading(ui, "Books", if wide { 20.0 } else { 28.0 });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon(ui, Sign::Gear, "Settings", false).clicked() {
                    self.to_settings();
                }
            });
        });
        if let Some((version, link)) = &self.update {
            let title = format!("Version {version} is out");
            group(ui, Some(if wide { colors.bg } else { colors.panel }), |ui, rows| {
                rows.item(ui, Item::new(&title).caption("Download it, close the app and open the file."), |ui| {
                    if button(ui, "Download", Kind::Normal) {
                        visit(link);
                    }
                });
            });
        }
        look::search(ui, &mut self.find, "find", if wide { colors.bg } else { colors.panel });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for source in SOURCES {
                if source == Service::Calibre && source != self.source && !self.is_ready(source) {
                    continue;
                }
                if look::chip(ui, source.name(), source == self.source) && source != self.source {
                    self.source = source;
                    self.keep("source", source.key().into());
                }
            }
        });
        if !self.waiting.is_empty() {
            let text = format!("{} scanned. Choose the book.", many(self.waiting.len(), "line"));
            look::badge(ui, None, &text, colors.warn, colors.warn_bg);
        }
        let foot = 48.0 + if self.file_says.is_empty() { 0.0 } else { 48.0 };
        let tall = (ui.available_height() - foot - 8.0).max(80.0);
        let area = ScrollArea::vertical().id_salt("all books").max_height(tall).min_scrolled_height(tall).auto_shrink(false);
        let fill = if wide { None } else { Some(colors.panel) };
        area.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(8.0);
            self.last_book(ui, wide, fill);
            self.all_books(ui, wide, fill);
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let name = if self.opening_file { "Opening…" } else { "Open a file" };
            ui.add_enabled_ui(!self.opening_file, |ui| {
                if Button::new(name, Kind::Large).sign(Sign::File).wide(ui.available_width()).show(ui).clicked() {
                    self.dialog = Some(Dialog::Book);
                }
            });
            if !self.file_says.is_empty() {
                say(ui, &self.file_says, normal(MEDIUM), colors.bad);
            }
        });
    }

    fn book_row(&self, ui: &mut Ui, rows: &mut Rows, book: &Book, caption: &str, wide: bool) -> bool {
        let key = book.key();
        let bad = self.trouble.as_ref().filter(|t| t.0 == key);
        let about = book.about();
        let opening = self.opening.as_ref() == Some(&key);
        let text = if opening { "Opening…" } else { bad.map_or(if caption.is_empty() { &about } else { caption }, |b| &b.1) };
        let mut item = Item::new(&book.title).caption(text).click(wide && self.current.as_ref() == Some(&key));
        if bad.is_some() && !opening {
            item = item.color(colors(ui).bad);
        }
        ui.push_id(&key, |ui| rows.item(ui, item, arrow).clicked()).inner && self.opening.is_none()
    }

    fn last_book(&mut self, ui: &mut Ui, wide: bool, fill: Option<egui::Color32>) {
        if !self.find.is_empty() || wide && self.current.is_some() {
            return;
        }
        let kept = || self.kept.get("last").map(|b| Book::read(b["from"].as_str().unwrap_or(""), b));
        let Some(book) = self.works.last().map(|w| w.book.clone()).or_else(kept) else { return };
        let ready = self.works.last().map_or(0, Work::ready);
        let caption = if ready > 0 { format!("{} to send", many(ready, "highlight")) } else { String::new() };
        heading(ui, "Last book", LARGE);
        if group(ui, fill, |ui, rows| ui.push_id("last", |ui| self.book_row(ui, rows, &book, &caption, wide)).inner) {
            // A file that was opened is still here. One from an earlier time isn't offered.
            if book.from == "file" { self.opened(book) } else { self.open(book) }
        }
        ui.add_space(16.0);
    }

    fn all_books(&mut self, ui: &mut Ui, wide: bool, fill: Option<egui::Color32>) {
        let source = self.source;
        let name = source.name();
        let mut again = false;
        look::bar(ui, |ui| {
            heading(ui, "All books", LARGE);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if matches!(self.lists.get(&source), Some(List::Here(_))) {
                    again = icon(ui, Sign::Again, "Load the books again", false).clicked();
                }
            });
        });
        if self.ready.is_none() {
            soft(ui, &format!("Loading your {name} books…"));
            return;
        }
        if !self.is_ready(source) && !source.here() {
            soft(ui, &format!("{name} isn't connected yet."));
            if button(ui, &format!("Connect {name}"), Kind::Large) {
                self.connect(source);
            }
            return;
        }
        let mut chosen = None;
        match self.lists.get(&source) {
            None | Some(List::Loading) => {
                soft(ui, &format!("Loading your {name} books…"));
            }
            Some(List::Failed(why)) => {
                soft(ui, why);
                again = button(ui, "Try again", Kind::Large);
            }
            Some(List::Here(all)) => {
                let some: Vec<&Book> = all.iter().filter(|b| b.fits(&self.find)).collect();
                if some.is_empty() {
                    let none = format!("No EPUB or PDF books in {name}.");
                    soft(ui, if all.is_empty() { &none } else { "No books match that search." });
                } else {
                    group(ui, fill, |ui, rows| {
                        for book in some.iter().take(200) {
                            if self.book_row(ui, rows, book, "", wide) {
                                chosen = Some((*book).clone());
                            }
                        }
                    });
                }
                if some.len() > 200 {
                    small(ui, &format!("Showing 200 of {}. Search to find the rest.", some.len()));
                }
            }
        }
        if again || !self.lists.contains_key(&source) {
            self.check_apps(|_| {});
            self.load(source, again, None);
        }
        if let Some(book) = chosen {
            self.open(book);
        }
    }

    fn book(&mut self, ui: &mut Ui, wide: bool) {
        let colors = colors(ui);
        ui.horizontal_top(|ui| {
            if !wide && icon(ui, Sign::Back, "Back to books", false).clicked() {
                self.screen = Screen::Books;
            }
            let room = ui.available_width() - 48.0;
            ui.vertical(|ui| {
                ui.set_width(room.max(100.0));
                ui.spacing_mut().item_spacing.y = 0.0;
                let title = self.open_work().map_or("No book open".to_owned(), |w| w.book.title.clone());
                heading(ui, &title, if wide { TITLE } else { LARGE });
                if self.current.is_none() || self.pen_kind == PenKind::Files {
                    return;
                }
                let connected = self.pen_kind == PenKind::Air && self.pen.state == "connected";
                let text = if self.pen_kind == PenKind::Types { "Ready for your pen".to_owned() } else { self.pen.words() };
                if connected {
                    let (sign, ink) = if self.pen.low() { (Sign::Warn, colors.bad) } else { (Sign::Check, colors.ok) };
                    look::signed(ui, sign, &text, normal(SMALL), ink);
                } else {
                    small(ui, &text);
                }
            });
            if icon(ui, Sign::Gear, "Settings", false).clicked() {
                self.to_settings();
            }
        });
        self.pen_bar(ui);
        if !self.typed.is_empty() {
            Frame::NONE.fill(colors.panel).corner_radius(16).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                small(ui, "Reading…");
                look::scan(ui, &self.typed);
            });
        }
        let hits: Vec<Hit> = self.open_work().map_or(Vec::new(), |w| w.live().cloned().collect());
        if hits.is_empty() {
            return centered(ui, |ui| self.nothing_yet(ui));
        }
        let check = hits.iter().filter(|h| h.place().is_none() && h.status == Status::Review).count();
        let lost = hits.iter().filter(|h| h.status == Status::Missing).count();
        let tall = (ui.available_height() - 56.0).max(80.0);
        let area = ScrollArea::vertical().id_salt(("hits", &self.current)).max_height(tall).min_scrolled_height(tall).auto_shrink(false);
        area.show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(736.0));
            ui.spacing_mut().item_spacing.y = 12.0;
            let mut count = many(hits.len(), "highlight");
            if check > 0 {
                count += &format!(", {check} to check");
            }
            if lost > 0 {
                count += &format!(", {lost} not found");
            }
            small(ui, &count);
            for hit in hits.iter().rev() {
                ui.push_id(hit.ids.first(), |ui| self.card(ui, hit));
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            look::bar(ui, |ui| {
                let n = hits.iter().filter(|h| h.sendable()).count();
                let text = if n > 0 {
                    format!("Send {}", many(n, "highlight"))
                } else if hits.iter().all(|h| h.sent) {
                    "All sent".into()
                } else {
                    "Send highlights".into()
                };
                ui.add_enabled_ui(n > 0, |ui| {
                    if Button::new(&text, Kind::Main).wide(240.0).show(ui).clicked() {
                        self.open_send();
                    }
                });
                if icon(ui, Sign::Keys, "Type a line", true).clicked() {
                    self.open_sheet(Sheet::Type { hit: None, text: String::new(), says: "" });
                }
            });
        });
    }

    /// What is wrong with the pen, the search or the sending, if no other place on the screen says so.
    fn pen_bar(&mut self, ui: &mut Ui) {
        let work = self.open_work();
        let some = work.is_some_and(|w| w.live().next().is_some());
        let (search, held) = work.filter(|_| some).map_or(Default::default(), |w| (w.why.clone(), w.held.clone()));
        let air = self.pen_kind == PenKind::Air;
        let (state, trouble) = (self.pen.state.clone(), self.pen_trouble.clone());
        let pen = match (air && some && state != "connected", self.pen.why.as_str()) {
            (false, _) => "",
            (true, "") if state == "off" => "The pen is off.",
            (true, why) => why,
        };
        let Some(why) = [trouble.as_str(), &search, &held, pen].into_iter().find(|w| !w.is_empty()).map(str::to_owned) else { return };
        let colors = colors(ui);
        Frame::NONE.fill(colors.warn_bg).corner_radius(12).inner_margin(Margin::symmetric(16, 8)).show(ui, |ui| {
            let first = air && some && trouble.is_empty() && state == "off";
            let again = some && trouble.is_empty() && !search.is_empty();
            let send = some && trouble.is_empty() && search.is_empty() && !held.is_empty();
            look::ends(ui, |ui| {
                if send && button(ui, "Send…", Kind::Normal) {
                    self.open_send();
                }
                if again && button(ui, "Try again", Kind::Normal) {
                    self.look_here();
                }
                if first && button(ui, "Connect pen", Kind::Normal) {
                    self.set_pen(true);
                }
            }, |ui| look::signed(ui, Sign::Warn, &why, normal(MEDIUM), colors.warn));
        });
    }

    fn nothing_yet(&mut self, ui: &mut Ui) {
        let colors = colors(ui);
        let say_ = |ui: &mut Ui, sign: Sign, title: &str, text: &str| {
            let (rect, _) = ui.allocate_exact_size(vec2(72.0, 72.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 36.0, colors.soft);
            sign.paint(ui.painter(), rect.center(), 32.0, colors.on_soft);
            heading(ui, title, TITLE);
            if !text.is_empty() {
                say(ui, text, normal(LARGE), colors.muted);
            }
            ui.add_space(8.0);
        };
        let main = |ui: &mut Ui, text: &str| Button::new(text, Kind::Main).wide(200.0).show(ui).clicked();
        let Some(work) = self.open_work() else {
            return say_(ui, Sign::Book, "Choose a book", "Your highlights go in the book you open.");
        };
        if work.busy {
            return say_(ui, Sign::Search, "Looking…", "Finding your words in the book.");
        }
        if !work.why.is_empty() {
            say_(ui, Sign::Warn, "The search didn't work", &work.why);
            if main(ui, "Try again") {
                self.look_here();
            }
            return;
        }
        let why = |other: &str| if self.pen.why.is_empty() { other.to_owned() } else { self.pen.why.clone() };
        match (self.pen_kind, self.pen.state.as_str()) {
            (PenKind::Types, _) => {
                say_(ui, Sign::Pen, "Scan a line", "Keep this window in front. What your pen types shows up here as a highlight.");
            }
            (PenKind::Files, _) => {
                say_(ui, Sign::File, "Add your scans", "Connect the pen with its cable, then open the text file it saved.");
                if main(ui, "Open a text file") {
                    self.dialog = Some(Dialog::Scans);
                }
            }
            (_, "connected") => {
                let title = if self.pen.reading { "Reading…" } else { "Scan a line" };
                say_(ui, Sign::Pen, title, "It shows up here as a highlight.");
            }
            (_, "looking") => {
                say_(ui, Sign::Pen, "Looking for your pen…", &why("Turn it on, and close Scanmarker's own app."));
                if button(ui, "Stop looking", Kind::Large) {
                    self.set_pen(false);
                }
            }
            _ => {
                let text = why("Close Scanmarker's own app first. The pen talks to one app at a time.");
                say_(ui, Sign::Pen, "Turn on your pen", &text);
                if main(ui, "Connect pen") {
                    self.set_pen(true);
                }
            }
        }
        if button(ui, "Type a line instead", Kind::Plain) {
            self.open_sheet(Sheet::Type { hit: None, text: String::new(), says: "" });
        }
    }

    fn card(&mut self, ui: &mut Ui, hit: &Hit) {
        let colors = colors(ui);
        let id = hit.ids[0];
        let warn = |sign, text: &str| Some((sign, text.to_owned(), colors.warn, colors.warn_bg));
        let held = self.open_work().is_some_and(|w| !w.held.is_empty());
        let soon = self.automatic && hit.by_itself() && !held && SERVICES.into_iter().any(|s| self.is_ready(s));
        let place = hit.place();
        let (label, mark) = match place {
            Some(p) => {
                let mark = if hit.sent && hit.note_failed {
                    warn(Sign::Warn, "Note not sent")
                } else if hit.sent {
                    Some((Sign::Check, "Sent".into(), colors.ok, colors.ok_bg))
                } else if hit.failed {
                    warn(Sign::Warn, "Not sent")
                } else if soon {
                    Some((Sign::Clock, "Sending soon".into(), colors.muted, colors.well))
                } else {
                    None
                };
                (p.label.as_str(), mark)
            }
            None if hit.status == Status::Missing => ("Your scan", warn(Sign::Warn, "Not found")),
            None if hit.places.len() > 1 => ("Not placed yet", warn(Sign::Warn, &format!("In {} places", hit.places.len()))),
            None => (hit.places.first().map_or("Not placed yet", |p| p.label.as_str()), warn(Sign::Warn, "Rough match")),
        };
        let margin = Margin { left: 16, right: 16, top: 4, bottom: 12 };
        Frame::NONE.fill(colors.panel).corner_radius(16).inner_margin(margin).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            look::bar(ui, |ui| {
                let layout = Layout::right_to_left(Align::Center);
                ui.with_layout(layout, |ui| {
                    if icon(ui, Sign::X, "Remove highlight", false).clicked() {
                        self.remove(id);
                    }
                    if let Some((sign, text, ink, fill)) = mark {
                        look::badge(ui, Some(sign), &text, ink, fill);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let text = egui::RichText::new(label).font(normal(SMALL)).color(colors.muted);
                        ui.add(egui::Label::new(text).truncate());
                    });
                });
            });
            let first = hit.places.first();
            match (place, first) {
                (Some(p), _) => look::words(ui, &p.before, &p.quote, &p.after, 32),
                (None, Some(p)) if hit.places.len() > 1 => look::words(ui, "", &p.quote, "", 0),
                (None, Some(p)) if hit.status != Status::Missing => {
                    look::words(ui, &p.before, &p.quote, &p.after, 32);
                    small(ui, &format!("You scanned: {}", hit.scan));
                }
                _ => {
                    look::scan(ui, &hit.scan);
                    small(ui, "These words aren't in this book. Scan them again, or fix what was misread.");
                }
            }
            if place.is_some() && !hit.note.is_empty() {
                let note = egui::Button::new(egui::RichText::new(&hit.note).font(normal(MEDIUM)).color(colors.fg));
                let note = note.fill(colors.bg).stroke(egui::Stroke::NONE).corner_radius(12).wrap();
                let shown = ui.add(note.min_size(vec2(ui.available_width(), 40.0))).on_hover_cursor(CursorIcon::PointingHand);
                if shown.on_hover_text("Edit note").clicked() {
                    self.open_sheet(Sheet::Note { hit: id, text: hit.note.clone() });
                }
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| self.card_buttons(ui, hit, id));
        });
    }

    fn card_buttons(&mut self, ui: &mut Ui, hit: &Hit, id: u64) {
        let fix = |main: &mut Main, ui: &mut Ui, kind| {
            if button(ui, "Fix the words", kind) {
                main.open_sheet(Sheet::Type { hit: Some(id), text: hit.scan.clone(), says: "" });
            }
        };
        if hit.status == Status::Missing {
            fix(self, ui, Kind::Normal);
        } else if hit.place().is_none() && hit.places.len() > 1 {
            if button(ui, "Choose the place", Kind::Normal) {
                self.open_sheet(Sheet::Place { hit: id, at: 0 });
            }
        } else if hit.place().is_none() {
            if button(ui, "It's right", Kind::Normal) {
                if let Some(hit) = self.open_work_mut().and_then(|w| w.hit_mut(id)) {
                    hit.at = Some(0);
                }
            }
            fix(self, ui, Kind::Plain);
        } else {
            if hit.note.is_empty() && Button::new("Add note", Kind::Plain).sign(Sign::Note).show(ui).clicked() {
                self.open_sheet(Sheet::Note { hit: id, text: String::new() });
            }
            if hit.sent && hit.note_failed && button(ui, "Send the note again", Kind::Normal) {
                if let Some(hit) = self.open_work_mut().and_then(|w| w.hit_mut(id)) {
                    hit.note_failed = false;
                }
                self.notes_here();
            }
            if !hit.sent && hit.places.len() > 1 && button(ui, "Change the place", Kind::Plain) {
                self.open_sheet(Sheet::Place { hit: id, at: hit.at.unwrap_or(0) });
            }
        }
    }

    fn notes_here(&mut self) {
        if let Some(key) = self.current.clone() {
            self.send_notes(&key);
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let colors = colors(ui);
        look::bar(ui, |ui| {
            if icon(ui, Sign::Back, "Back", false).clicked() {
                self.screen = if self.current.is_some() { Screen::Book } else { Screen::Books };
            }
            heading(ui, "Settings", 28.0);
        });
        ScrollArea::vertical().id_salt("settings").auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(736.0));
            let part = |ui: &mut Ui, title: &str| {
                ui.add_space(16.0);
                heading(ui, title, LARGE);
            };
            part(ui, "Pen");
            group(ui, Some(colors.panel), |ui, rows| self.pen_settings(ui, rows));
            part(ui, "Sending");
            group(ui, Some(colors.panel), |ui, rows| {
                rows.item(ui, Item::new("Send automatically"), |ui| {
                    if look::switch(ui, "Send automatically", self.automatic) {
                        self.set_automatic(!self.automatic);
                    }
                    if icon(ui, Sign::Help, "About sending automatically", false).clicked() {
                        self.open_sheet(Sheet::Automatic);
                    }
                });
            });
            part(ui, "Your apps");
            group(ui, Some(colors.panel), |ui, rows| {
                for service in SERVICES {
                    self.app_settings(ui, rows, service);
                }
            });
            part(ui, "Help");
            group(ui, Some(colors.panel), |ui, rows| {
                if self.pen.scans > 0 && rows.item(ui, Item::new("Save a pen recording").click(false), arrow).clicked() {
                    self.save_recording();
                }
                if rows.item(ui, Item::new("Privacy").click(false), arrow).clicked() {
                    visit(&format!("{SITE}PRIVACY.md"));
                }
                rows.item(ui, Item::new("Version"), |ui| {
                    soft(ui, highlighter::VERSION);
                });
            });
        });
    }

    fn pen_settings(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let bad = colors(ui).bad;
        let kind = PEN_KINDS.iter().find(|k| k.0 == self.pen_kind).map_or("", |k| k.2);
        let right = |ui: &mut Ui| {
            arrow(ui);
            soft(ui, kind);
        };
        if rows.item(ui, Item::new("Kind of pen").click(false), right).clicked() {
            self.open_sheet(Sheet::Pen);
        }
        if self.pen_kind != PenKind::Air {
            return;
        }
        let says = if self.pen.why.is_empty() { self.pen.words() } else { self.pen.why.clone() };
        let mut item = Item::new("Connection").caption(&says);
        if self.pen.low() {
            item = item.color(bad);
        }
        let on = self.pen.state != "off";
        rows.item(ui, item, |ui| {
            if button(ui, if on { "Disconnect" } else { "Connect" }, Kind::Normal) {
                self.set_pen(!on);
            }
        });
        rows.block(ui, |ui| {
            say(ui, "Hand you scan with", normal(LARGE), colors(ui).fg);
            let hands = ["left", "right", "auto"];
            let now = hands.iter().position(|h| *h == self.pen.hand).unwrap_or(0);
            if let Some(n) = look::segments(ui, &["Left", "Right", "Either"], now) {
                self.pen.hand = hands[n].into();
                self.wire.ask("pen_hand", json!({"hand": hands[n]}), |main, done| {
                    if let Err(why) = done {
                        main.pen_trouble = why;
                    }
                });
            }
        });
    }

    fn app_settings(&mut self, ui: &mut Ui, rows: &mut Rows, service: Service) {
        let name = service.name();
        let good = colors(ui).ok;
        let connected = |ui: &mut Ui| {
            say(ui, "Connected", normal(MEDIUM), good);
            Sign::Check.show(ui, 16.0, good);
        };
        if self.ready.is_none() || self.absent(service) {
            let text = if self.ready.is_none() { "Checking…" } else { "Not installed" };
            rows.item(ui, Item::new(name), |ui| {
                soft(ui, text);
            });
        } else if service.here() && self.is_ready(service) {
            rows.item(ui, Item::new(name), connected);
        } else if service.here() {
            let why = self.why(service);
            rows.item(ui, Item::new(name).caption(&why).color(colors(ui).bad), |ui| {
                if Button::new("Try again", Kind::Normal).name(&format!("Try again: {name}")).show(ui).clicked() {
                    self.check_apps(|_| {});
                }
            });
        } else if self.is_ready(service) {
            let right = |ui: &mut Ui| {
                arrow(ui);
                connected(ui);
            };
            if rows.item(ui, Item::new(name).click(false), right).clicked() {
                self.open_sheet(Sheet::Connected { service, says: String::new() });
            }
        } else {
            rows.item(ui, Item::new(name), |ui| {
                if Button::new("Connect", Kind::Normal).name(&format!("Connect {name}")).show(ui).clicked() {
                    self.connect(service);
                }
            });
        }
    }

    fn message(&mut self, ui: &mut Ui) {
        let Some(toast) = &self.toast else { return };
        let colors = colors(ui);
        let mut act = false;
        let area = egui::Area::new(Id::unique("toast")).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -88.0));
        area.show(ui.ctx(), |ui| {
            let margin = Margin { left: 16, right: 8, top: 4, bottom: 4 };
            Frame::NONE.fill(colors.fg).corner_radius(16).inner_margin(margin).show(ui, |ui| {
                ui.set_max_width(400.0);
                ui.horizontal(|ui| {
                    let text = egui::RichText::new(&toast.text).font(normal(MEDIUM)).color(colors.bg);
                    let label = ui.scope(|ui| {
                        ui.set_max_width(260.0);
                        ui.add(egui::Label::new(text).wrap())
                    });
                    let live = |node: &mut egui::accesskit::Node| node.set_live(egui::accesskit::Live::Polite);
                    ui.ctx().accesskit_node_builder(label.inner.id, live);
                    let text = egui::RichText::new(toast.label).font(strong(MEDIUM)).color(colors.bg).underline();
                    act = ui.add(egui::Button::new(text).frame(false).min_size(vec2(0.0, look::TAP))).clicked();
                });
            });
        });
        if act {
            if let Some(toast) = self.toast.take() {
                self.act(toast.act);
            }
        }
    }

    // ---- sheets ----

    fn connect(&mut self, service: Service) {
        if service != Service::BookFusion {
            return self.open_sheet(Sheet::Connect { service, key: String::new(), says: String::new(), busy: false });
        }
        self.open_sheet(Sheet::Code { code: None, says: String::new() });
        self.get_code();
    }

    fn connected(&mut self, service: Service) {
        self.lists.remove(&service);
        self.check_apps(move |main| {
            if matches!(&main.sheets.last(), Some(Sheet::Connect { .. } | Sheet::Code { .. })) {
                main.sheets.pop();
            }
        });
    }

    fn get_code(&mut self) {
        let mine = self.sign_in.fetch_add(1, Ordering::Relaxed) + 1;
        let (wire, newest) = (self.wire.clone(), self.sign_in.clone());
        let show = move |main: &mut Main, new: Option<(String, String)>, why: String| {
            if let Some(Sheet::Code { code, says }) = main.sheets.last_mut() {
                (*code, *says) = (new, why);
            }
        };
        std::thread::spawn(move || {
            let current = || newest.load(Ordering::Relaxed) == mine;
            let fail = |why: String| {
                if current() {
                    wire.tell(move |main| show(main, None, why));
                }
            };
            let got = match ask(&wire.app, "connect_bookfusion", &json!({})) {
                Ok(got) => got,
                Err(why) => return fail(why),
            };
            let text = |name: &str| got[name].as_str().unwrap_or("").to_owned();
            let code = (text("code"), text("link"));
            if current() {
                wire.tell(move |main| show(main, Some(code), String::new()));
            }
            loop {
                std::thread::sleep(Duration::from_secs(got["every"].as_u64().unwrap_or(5)));
                if !current() {
                    return;
                }
                match ask(&wire.app, "poll_bookfusion", &json!({})) {
                    Ok(answer) if answer["waiting"] == true => {}
                    Ok(_) => {
                        wire.tell(|main| main.connected(Service::BookFusion));
                        return;
                    }
                    Err(why) => return fail(why),
                }
            }
        });
    }

    fn sheet(&mut self, ui: &mut Ui) {
        let gone = match self.sheets.last() {
            Some(Sheet::Place { hit, .. } | Sheet::Note { hit, .. } | Sheet::Type { hit: Some(hit), .. }) => {
                self.open_work().is_none_or(|w| w.hit(*hit).is_none())
            }
            Some(Sheet::Send | Sheet::Target { .. } | Sheet::Sent | Sheet::Type { .. }) => self.current.is_none(),
            _ => false,
        };
        if gone {
            self.sheets.pop();
        }
        let Some(mut sheet) = self.sheets.pop() else { return };
        self.first = std::mem::take(&mut self.fresh_sheet);
        let depth = self.sheets.len();
        let colors = colors(ui);
        let space = ui.ctx().content_rect();
        let wide = (space.width() - 80.0).min(432.0);
        let title = self.sheet_title(&sheet);
        let frame = Frame::NONE.fill(colors.bg).corner_radius(24).inner_margin(Margin::same(24));
        let modal = egui::Modal::new(Id::unique(("sheet", depth, std::mem::discriminant(&sheet)))).frame(frame).backdrop_color(colors.shade);
        let shown = modal.show(ui.ctx(), |ui| {
            ui.set_width(wide);
            ui.spacing_mut().item_spacing.y = 16.0;
            let mut close = false;
            look::bar(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = icon(ui, Sign::X, "Close", true).clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| heading(ui, &title, TITLE));
                });
            });
            // Otherwise it would only get the height it had before, and not grow along with what is in it.
            let tall = (space.height() * 0.9 - 104.0).max(120.0);
            let area = ScrollArea::vertical().max_height(tall).min_scrolled_height(tall);
            let next = area.show(ui, |ui| {
                ui.set_width(wide);
                self.sheet_inside(ui, &mut sheet)
            });
            if close { Next::Back } else { next.inner }
        });
        let next = if shown.should_close() { Next::Back } else { shown.inner };
        // Drawing it can have opened another one.
        let above = self.sheets.split_off(depth.min(self.sheets.len()));
        match next {
            Next::Back => {
                if matches!(sheet, Sheet::Code { .. }) {
                    self.sign_in.fetch_add(1, Ordering::Relaxed);
                }
            }
            Next::Replace(other) => self.open_sheet(other),
            Next::Stay => self.sheets.push(sheet),
            Next::Open(other) => {
                self.sheets.push(sheet);
                self.open_sheet(other);
            }
        }
        self.sheets.extend(above);
    }

    fn sheet_title(&self, sheet: &Sheet) -> String {
        match sheet {
            Sheet::Pen => "Kind of pen".into(),
            Sheet::Automatic => "Send automatically".into(),
            Sheet::Place { .. } => "Choose the place".into(),
            Sheet::Note { .. } => "Note".into(),
            Sheet::Type { hit: Some(_), .. } => "Fix the words".into(),
            Sheet::Type { .. } => "Type a line".into(),
            Sheet::Send => format!("Send {}", many(self.open_work().map_or(0, Work::ready), "highlight")),
            Sheet::Target { service, .. } => format!("Book in {}", service.name()),
            Sheet::Sent => match self.open_work().and_then(|w| w.sending.as_ref()) {
                Some(s) if s.busy => "Sending…".into(),
                Some(s) if s.rows.iter().all(|r| r.error) => "Not sent".into(),
                _ => "Sent".into(),
            },
            Sheet::Connect { service, .. } => format!("Connect {}", service.name()),
            Sheet::Code { .. } => "Connect BookFusion".into(),
            Sheet::Connected { service, .. } => service.name().into(),
        }
    }

    fn sheet_inside(&mut self, ui: &mut Ui, sheet: &mut Sheet) -> Next {
        let colors = colors(ui);
        let wide = ui.available_width();
        let full = |ui: &mut Ui, text: &str, kind| Button::new(text, kind).wide(wide).show(ui).clicked();
        let error = |ui: &mut Ui, says: &str| {
            if !says.is_empty() {
                say(ui, says, normal(MEDIUM), colors.bad);
            }
        };
        let done = |done: bool| if done { Next::Back } else { Next::Stay };
        match sheet {
            Sheet::Pen => {
                let mut chosen = None;
                group(ui, Some(colors.panel), |ui, rows| {
                    for (kind, key, name, such) in PEN_KINDS {
                        let on = kind == self.pen_kind;
                        let right = |ui: &mut Ui| {
                            if on {
                                Sign::Check.show(ui, 18.0, colors.fg);
                            }
                        };
                        if rows.item(ui, Item::new(name).caption(such).click(on), right).clicked() {
                            chosen = Some((kind, key));
                        }
                    }
                });
                if let Some((kind, key)) = chosen {
                    self.pen_kind = kind;
                    self.typed.clear();
                    self.keep("penKind", key.into());
                    if kind != PenKind::Air && self.pen.state != "off" {
                        self.set_pen(false);
                    }
                }
                done(chosen.is_some())
            }
            Sheet::Automatic => {
                let text = format!("The app sends a highlight {PAUSE} seconds after your last scan, if it is certain of the place in the book.");
                say(ui, &text, normal(MEDIUM), colors.fg);
                say(ui, "The others wait until you press Send.", normal(MEDIUM), colors.fg);
                done(full(ui, "OK", Kind::Main))
            }
            Sheet::Place { hit, at } => {
                let places = self.open_work().and_then(|w| w.hit(*hit)).map_or(Vec::new(), |h| h.places.clone());
                for (n, place) in places.iter().enumerate() {
                    let fill = if n == *at { colors.soft } else { colors.panel };
                    let shown = Frame::NONE.fill(fill).corner_radius(16).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
                            let ink = if n == *at { colors.accent } else { colors.track };
                            ui.painter().circle_stroke(rect.center(), 8.0, egui::Stroke::new(2.0, ink));
                            if n == *at {
                                ui.painter().circle_filled(rect.center(), 4.5, ink);
                            }
                            small(ui, &place.label);
                        });
                        look::words(ui, &place.before, &place.quote, &place.after, 60);
                    });
                    let whole = ui.interact(shown.response.rect, ui.scope_id().with(("place", n)), egui::Sense::click());
                    let name = format!("{}: {}{}{}", place.label, place.before, place.quote, place.after);
                    whole.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, n == *at, &name));
                    if whole.has_focus() {
                        ui.painter().rect_stroke(whole.rect, 16.0, egui::Stroke::new(2.0, colors.accent), egui::StrokeKind::Inside);
                    }
                    if whole.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        *at = n;
                    }
                }
                let use_it = full(ui, "Use this place", Kind::Main);
                if use_it {
                    if let Some(hit) = self.open_work_mut().and_then(|w| w.hit_mut(*hit)).filter(|h| h.places.len() > *at) {
                        hit.at = Some(*at);
                    }
                }
                done(use_it)
            }
            Sheet::Note { hit, text } => {
                let edit = ui.add(field(text, "note", colors, 5));
                if self.first {
                    edit.request_focus();
                }
                edit.accessible_name("Note");
                let sent = self.open_work().and_then(|w| w.hit(*hit)).is_some_and(|h| h.sent);
                let save = full(ui, if sent { "Save and send note" } else { "Save note" }, Kind::Main);
                if save {
                    if let Some(hit) = self.open_work_mut().and_then(|w| w.hit_mut(*hit)) {
                        (hit.note, hit.note_failed) = (text.trim().to_owned(), false);
                    }
                    self.notes_here();
                }
                done(save)
            }
            Sheet::Type { hit, text, says } => {
                if hit.is_none() && self.pen_kind != PenKind::Air && full(ui, "Open a text file", Kind::Large) {
                    self.dialog = Some(Dialog::Scans);
                }
                let edit = ui.add(field(text, "typed words", colors, 5));
                if self.first {
                    edit.request_focus();
                }
                edit.accessible_name(if hit.is_some() { "Fix the words" } else { "Type a line" });
                if hit.is_none() {
                    small(ui, "Leave an empty line between separate highlights.");
                }
                error(ui, says);
                if !full(ui, if hit.is_some() { "Find these words" } else { "Add" }, Kind::Main) {
                    return Next::Stay;
                }
                if text.trim().is_empty() {
                    *says = "Type some words from the book first.";
                    self.fresh_sheet = true;
                    return Next::Stay;
                }
                if let Some(work) = self.open_work_mut() {
                    work.type_in(text.trim(), *hit);
                }
                self.look_here();
                Next::Back
            }
            Sheet::Send => self.send_sheet(ui),
            Sheet::Target { service, find } => self.target_sheet(ui, *service, find),
            Sheet::Sent => {
                let Some(sending) = self.open_work().and_then(|w| w.sending.as_ref()) else { return Next::Back };
                group(ui, Some(colors.panel), |ui, rows| {
                    for row in &sending.rows {
                        rows.block(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let (sign, ink) = if row.busy {
                                (Sign::Clock, colors.muted)
                            } else if row.error || !row.bad.is_empty() {
                                (Sign::Warn, colors.warn)
                            } else {
                                (Sign::Check, colors.ok)
                            };
                            look::signed(ui, sign, row.service.name(), strong(LARGE), ink);
                            say(ui, &row.says, normal(MEDIUM), colors.fg);
                            for quote in &row.bad {
                                let short: String = quote.chars().take(120).collect();
                                small(ui, &format!("“{short}{}”", if short.len() < quote.len() { "…" } else { "" }));
                            }
                        });
                    }
                });
                let none = !sending.busy && sending.rows.iter().all(|r| r.error);
                let kind = if sending.busy { Kind::Large } else { Kind::Main };
                done(full(ui, if none { "Back to highlights" } else { "Keep scanning" }, kind))
            }
            Sheet::Connect { service, key, says, busy } => {
                let service = *service;
                let (site, name, how, link) = if service == Service::Readwise {
                    ("readwise.io", "Access token", "Sign in there and copy the access token.", "https://readwise.io/access_token")
                } else {
                    let link = "https://www.zotero.org/settings/keys/new";
                    ("zotero.org", "Key", "Sign in there, press Save Key and copy the key.", link)
                };
                say(ui, how, normal(MEDIUM), colors.fg);
                if full(ui, &format!("Open {site}"), Kind::Large) {
                    visit(link);
                }
                say(ui, name, strong(MEDIUM), colors.fg);
                let edit = ui.add(field(key, "key", colors, 1).password(true));
                if self.first {
                    edit.request_focus();
                }
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                edit.accessible_name(name);
                error(ui, says);
                let go = ui.add_enabled_ui(!*busy, |ui| full(ui, "Connect", Kind::Main)).inner;
                if (go || enter) && !*busy {
                    if key.trim().is_empty() {
                        *says = format!("Paste the {} first.", name.to_lowercase());
                        self.fresh_sheet = true;
                        return Next::Stay;
                    }
                    (*busy, *says) = (true, String::new());
                    let action = if service == Service::Readwise { "connect_readwise" } else { "connect_zotero" };
                    self.wire.ask(action, json!({"token": key}), move |main, got| match got {
                        Ok(_) => main.connected(service),
                        Err(why) => {
                            if let Some(Sheet::Connect { says, busy, .. }) = main.sheets.last_mut() {
                                (*says, *busy) = (why, false);
                            }
                        }
                    });
                }
                Next::Stay
            }
            Sheet::Code { code, says } => {
                match code {
                    Some((code, link)) => {
                        say(ui, "Enter this code at bookfusion.com/device. BookFusion will call this app “KOReader”.", normal(MEDIUM), colors.fg);
                        ui.vertical_centered(|ui| {
                            let code = egui::RichText::new(code.as_str()).font(strong(28.0)).extra_letter_spacing(2.0).color(colors.fg);
                            ui.add(egui::Label::new(code).selectable(true));
                        });
                        if full(ui, "Open bookfusion.com", Kind::Main) {
                            visit(link);
                        }
                        soft(ui, "Waiting for you to enter it…");
                    }
                    None if says.is_empty() => {
                        soft(ui, "Getting a code…");
                    }
                    None => {
                        error(ui, says);
                        if full(ui, "Get a new code", Kind::Main) {
                            says.clear();
                            self.get_code();
                        }
                    }
                }
                Next::Stay
            }
            Sheet::Connected { service, says } => {
                look::signed(ui, Sign::Check, "Connected", normal(MEDIUM), colors.ok);
                error(ui, says);
                if full(ui, "Disconnect", Kind::Large) {
                    let service = *service;
                    self.wire.ask("disconnect", json!({"from": service.key()}), move |main, got| match got {
                        Ok(_) => {
                            main.lists.remove(&service);
                            main.check_apps(|main| {
                                if matches!(main.sheets.last(), Some(Sheet::Connected { .. })) {
                                    main.sheets.pop();
                                }
                            });
                        }
                        Err(why) => {
                            if let Some(Sheet::Connected { says, .. }) = main.sheets.last_mut() {
                                *says = why;
                            }
                        }
                    });
                }
                Next::Stay
            }
        }
    }

    fn send_sheet(&mut self, ui: &mut Ui) -> Next {
        let colors = colors(ui);
        let Some(key) = self.current.clone() else { return Next::Back };
        let mut next = Next::Stay;
        let mut retry = false;
        let (mut switched, mut connect) = (None, None);
        let mut wanted = HashSet::new();
        for service in SERVICES {
            if self.is_ready(service) {
                self.aim(&key, service);
                if !self.lists.contains_key(&service) {
                    wanted.insert(service);
                }
            }
        }
        for service in wanted {
            self.load(service, false, None);
        }
        let Some(work) = self.open_work() else { return Next::Back };
        group(ui, Some(colors.panel), |ui, rows| {
            for service in SERVICES {
                let name = service.name();
                let to = work.to.get(&service);
                if self.absent(service) && !to.is_some_and(|t| t.on && t.id.is_some()) {
                    continue;
                }
                let item = |caption| Item { bold: true, ..Item::new(name).caption(caption) };
                let mut again = |ui: &mut Ui| retry |= button(ui, "Try again", Kind::Normal);
                if self.ready.is_none() {
                    rows.item(ui, item("Checking…"), |_| {});
                } else if !self.is_ready(service) && service.here() {
                    let why = self.why(service);
                    rows.item(ui, item(&why).color(colors.bad), again);
                } else if !self.is_ready(service) {
                    rows.item(ui, item("Not connected"), |ui| {
                        if Button::new("Connect", Kind::Normal).name(&format!("Connect {name}")).show(ui).clicked() {
                            connect = Some(service);
                        }
                    });
                } else if let Some(List::Failed(why)) = self.lists.get(&service) {
                    rows.item(ui, item(why).color(colors.bad), &mut again);
                } else if let (Some(List::Here(all)), Some(to)) = (self.lists.get(&service), to) {
                    let book = to.id.as_ref().map(|id| all.iter().find(|b| b.id == *id).map_or("Highlights list", |b| &b.title));
                    let text = if book.is_some() { "Change" } else { "Choose book" };
                    rows.item(ui, item(book.unwrap_or("No book chosen")), |ui| {
                        if book.is_some() && look::switch(ui, &format!("Send to {name}"), to.on) {
                            switched = Some((service, !to.on));
                        }
                        if Button::new(text, Kind::Link).name(&format!("{text} in {name}")).show(ui).clicked() {
                            next = Next::Open(Sheet::Target { service, find: String::new() });
                        }
                    });
                } else {
                    rows.item(ui, item("Looking for this book…"), |_| {});
                }
            }
        });
        let left = work.live().filter(|h| !h.sent && h.place().is_none()).count();
        if left > 0 {
            let (needs, stays) = if left == 1 { ("needs", "stays") } else { ("need", "stay") };
            soft(ui, &format!("{} still {needs} checking and {stays} here.", many(left, "highlight")));
        }
        let can = work.ready() > 0 && !self.going(work).is_empty();
        let go = ui.add_enabled_ui(can, |ui| Button::new("Send", Kind::Main).wide(ui.available_width()).show(ui).clicked()).inner;
        if go {
            self.start_sending(&key, false);
            return Next::Replace(Sheet::Sent);
        }
        if retry {
            self.lists.retain(|_, list| !matches!(list, List::Failed(_)));
            self.check_apps(|_| {});
        }
        if let Some((service, on)) = switched {
            if let Some(to) = self.work(&key).and_then(|w| w.to.get_mut(&service)) {
                to.on = on;
            }
            self.remember_targets(&key);
        }
        if let Some(service) = connect {
            self.connect(service);
        }
        next
    }

    fn target_sheet(&mut self, ui: &mut Ui, service: Service, find: &mut String) -> Next {
        let colors = colors(ui);
        let Some(key) = self.current.clone() else { return Next::Back };
        let search = look::search(ui, find, "find target", colors.panel);
        if self.first {
            search.request_focus();
        }
        let now = self.open_work().and_then(|w| w.to.get(&service)?.id.clone());
        let mut chosen = None;
        match self.lists.get(&service) {
            Some(List::Here(all)) => {
                let some: Vec<&Book> = all.iter().filter(|b| service.takes(b) && b.fits(find)).collect();
                let list = service == Service::Readwise && find.trim().is_empty();
                if some.is_empty() && !list {
                    soft(ui, "No books match that search.");
                }
                group(ui, Some(colors.panel), |ui, rows| {
                    let mut option = |ui: &mut Ui, id: &str, title: &str, caption: &str| {
                        let on = now.as_deref() == Some(id);
                        let right = |ui: &mut Ui| {
                            if on {
                                Sign::Check.show(ui, 18.0, colors.fg);
                            }
                        };
                        let item = Item::new(title).caption(caption).click(on);
                        if ui.push_id(id, |ui| rows.item(ui, item, right).clicked()).inner {
                            chosen = Some(id.to_owned());
                        }
                    };
                    if list {
                        option(ui, "", "Highlights list", "Not marked on a page");
                    }
                    for book in some.iter().take(100) {
                        option(ui, &book.id, &book.title, &book.about());
                    }
                });
                if some.len() > 100 {
                    small(ui, &format!("Showing 100 of {}. Search to find the rest.", some.len()));
                }
            }
            Some(List::Failed(why)) => {
                say(ui, why, normal(MEDIUM), colors.bad);
            }
            _ => {
                soft(ui, &format!("Loading your {} books…", service.name()));
            }
        }
        if Button::new("Load the list again", Kind::Large).wide(ui.available_width()).show(ui).clicked() {
            self.load(service, true, None);
        }
        if chosen.is_none() {
            return Next::Stay;
        }
        if let Some(to) = self.work(&key).and_then(|w| w.to.get_mut(&service)) {
            (to.on, to.id, to.looked) = (true, chosen, true);
        }
        self.remember_targets(&key);
        Next::Back
    }
}
