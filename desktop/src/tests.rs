//! Presses the window's buttons, with stand-ins for the online services. Needs no screen.

#[path = "../../core/tests/services/mod.rs"]
mod services;

use crate::window::Main;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use highlighter::app::{App, Device};
use highlighter::pen::{Link, Pen};
use highlighter::Addresses;
use services::{Services, KEY};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// What the stand-in for Readwise has kept.
const PASSAGE: &str =
    "twice she had peeped into the book her sister was reading, but it had no pictures or conversations in it, “and";

struct Connected(Weak<Pen>);

impl Link for Connected {
    fn start(&self) {
        self.0.upgrade().unwrap().tell("connected", "");
    }

    fn stop(&self) {
        self.0.upgrade().unwrap().tell("off", "");
    }
}

struct Pretend {
    folder: PathBuf,
    secrets: Mutex<HashMap<String, String>>,
}

impl Device for Pretend {
    fn kind(&self) -> &'static str {
        "computer"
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

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/data")
}

struct Trial {
    window: Harness<'static, Main>,
    services: Arc<Services>,
    folder: PathBuf,
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Trial {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("adh-window-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let services = Services::start(data().join("alice.epub"));
        let window = Self::open(&services, &folder);
        Trial { window, services, folder }
    }

    fn open(services: &Services, folder: &Path) -> Harness<'static, Main> {
        let at = || services.address.clone();
        let addresses = Addresses { zotero: at(), zotero_online: at(), readwise: at(), bookfusion: at(), github: at() };
        let secrets = Mutex::new(HashMap::from([("readwise".into(), KEY.into())]));
        let app = App::new(Arc::new(Pretend { folder: folder.into(), secrets }), addresses);
        let size = egui::vec2(960.0, 860.0);
        Harness::builder().with_size(size).allow_missing_glyphs().build_eframe(|made| Main::new(app, made.egui_ctx.clone()))
    }

    /// Waits until this is on the screen.
    fn see(&mut self, text: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.sees(text) {
            assert!(Instant::now() < end, "never saw {text:?}, only {:?}", self.texts());
            std::thread::sleep(Duration::from_millis(10));
            self.window.run_steps(2);
        }
    }

    fn sees(&self, text: &str) -> bool {
        self.texts().iter().any(|t| t.contains(text))
    }

    /// Everything a screen reader finds.
    fn texts(&self) -> Vec<String> {
        let all = self.window.query_all_by(|_| true);
        all.flat_map(|n| [n.accesskit_node().label(), n.accesskit_node().value()]).flatten().collect()
    }

    fn press(&mut self, name: &str) {
        self.see(name);
        self.window.get_by_role_and_label(egui::accesskit::Role::Button, name).click();
        self.window.run_steps(3);
    }

    fn write(&mut self, text: &str) {
        self.window.event(egui::Event::Text(text.into()));
        self.window.run_steps(2);
    }

    /// Opens the book and has a passage of it in place.
    fn begin(&mut self) {
        self.press("Alice, Carroll, EPUB");
        self.see("Turn on your pen");
        self.press("Type a line instead");
        self.write(PASSAGE);
        self.press("Add");
        self.see("Send 1 highlight");
    }
}

#[test]
fn from_a_book_to_the_apps() {
    let mut t = Trial::new("whole");
    t.begin();
    t.press("Add note");
    t.write("a note");
    t.press("Save note");
    t.press("Send 1 highlight");
    t.see("Highlights list");
    t.press("Send");
    t.see("Sent");
    t.see("1 added");
    t.press("Keep scanning");
    t.see("All sent");
    assert_eq!(t.services.annotations.lock().unwrap()[0]["annotationComment"], "a note");
    let received = t.services.received.lock().unwrap().iter().filter(|r| r.0 == "/api/v2/highlights/").count();
    assert_eq!(received, 1, "Readwise");
    // Another note for the same highlight
    t.press("a note");
    t.write(", and more");
    t.press("Save and send note");
    t.see("Note sent.");
    assert!(!t.services.changed.lock().unwrap().is_empty());
}

#[test]
fn removed_and_brought_back() {
    let mut t = Trial::new("undo");
    t.begin();
    t.press("Remove highlight");
    t.see("Turn on your pen");
    t.press("Undo");
    t.see("Send 1 highlight");
}

#[test]
fn words_that_are_not_there_can_be_fixed() {
    let mut t = Trial::new("fix");
    t.press("Alice, Carroll, EPUB");
    t.press("Type a line instead");
    t.press("Add");
    t.see("Type some words from the book first.");
    t.write("purple bananas sing loudly at midnight");
    t.press("Add");
    t.see("Not found");
    t.press("Fix the words");
    t.window.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    t.write(PASSAGE);
    t.press("Find these words");
    t.see("Send 1 highlight");
    assert!(!t.sees("Not found"));
}

#[test]
fn signing_in_and_out() {
    let mut t = Trial::new("sign-in");
    t.see("BookFusion");
    t.window.get_by_label("BookFusion").click();
    t.window.run_steps(3);
    t.press("Connect BookFusion");
    t.see("Waiting for you to enter it…");
    t.see("BookFusion answered 404");      // for the list of books, which the stand-in lacks
}

#[test]
fn settings_stay() {
    let mut t = Trial::new("settings");
    t.see("Books");
    t.window.get_all_by_label("Settings").next().unwrap().click();
    t.window.run_steps(3);
    t.press("Kind of pen");
    t.press("Pen that types, Many C-Pens");
    t.window.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Send automatically").click();
    t.window.run_steps(3);
    t.window = Trial::open(&t.services, &t.folder);
    t.press("Alice, Carroll, EPUB");
    t.see("Ready for your pen");
    // What the pen types arrives, whatever has the focus, and Enter ends the line.
    let ctx = t.window.ctx.clone();
    let enter = egui::Event::Key {
        key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
    };
    let events = PASSAGE.chars().map(|c| egui::Event::Text(c.into()));
    let mut input = egui::RawInput { events: events.chain([enter]).collect(), ..Default::default() };
    eframe::App::raw_input_hook(t.window.state_mut(), &ctx, &mut input);
    assert!(input.events.is_empty());
    t.see("Sending soon");
    // 15 seconds later it has gone by itself.
    t.see("Sent");
    t.see("sent to Zotero and Readwise");
}

#[test]
fn a_narrow_window_shows_one_screen_at_a_time() {
    let mut t = Trial::new("narrow");
    t.window.set_size(egui::vec2(400.0, 600.0));
    t.press("Alice, Carroll, EPUB");
    t.see("Turn on your pen");
    assert!(!t.sees("Search books"));
    t.press("Back to books");
    t.see("Last book");
}
