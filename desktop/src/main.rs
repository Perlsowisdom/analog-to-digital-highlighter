//! Analog to Digital Highlighter on a computer: the app in a window of its own.
//!
//! Options: --no-window, and --play FILE..., which takes in recorded scans as if the pen sent them.

#![windows_subsystem = "windows"]

#[cfg(windows)]
mod bluetooth;
#[cfg(windows)]
mod secrets;
#[cfg(not(windows))]
mod trial;

use highlighter::app::App;
use highlighter::server::Server;
use highlighter::{log::note, model::Model, reader, Addresses};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PORT: u16 = 8766;

fn base() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share");
    std::env::var_os("LOCALAPPDATA").map_or_else(home, PathBuf::from)
}

fn folder() -> PathBuf {
    std::env::var_os("ADH_FOLDER").map_or_else(|| base().join("AnalogToDigitalHighlighter"), PathBuf::from)
}

struct Computer;

#[cfg(windows)]
impl highlighter::app::Device for Computer {
    fn kind(&self) -> &'static str {
        "computer"
    }

    fn folder(&self) -> PathBuf {
        folder()
    }

    fn link(&self, pen: &Arc<highlighter::pen::Pen>) -> Box<dyn highlighter::pen::Link> {
        Box::new(bluetooth::Link::new(pen))
    }

    fn secret(&self, name: &str) -> Option<String> {
        secrets::get(name)
    }

    fn keep(&self, name: &str, value: Option<&str>) {
        match value {
            Some(value) => secrets::keep(name, value),
            None => secrets::forget(name),
        }
    }
}

/// Takes over what the first version of the app remembered.
fn move_in() {
    let (old, new) = (base().join("ScanToEbook"), folder());
    if new.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(&new);
    for name in ["sent.json", "settings.json"] {
        let _ = std::fs::copy(old.join(name), new.join(name));
    }
}

/// There is no console, so notes go into a file, which begins anew each time.
fn keep_log() {
    static LOG: Mutex<Option<std::fs::File>> = Mutex::new(None);
    *highlighter::lock(&LOG) = std::fs::File::create(folder().join("log.txt")).ok();
    highlighter::log::keep_with(|text| {
        if let Some(log) = highlighter::lock(&LOG).as_mut() {
            let _ = writeln!(log, "{text}");
        }
    });
}

/// Where the files that come with the app are: beside the program.
fn part(name: &str) -> PathBuf {
    let own = || std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_owned())).unwrap_or_default();
    std::env::var_os("ADH_PARTS").map_or_else(own, PathBuf::from).join(name)
}

/// Loads the text recognition while the window opens.
fn get_ready() {
    let library = part(if cfg!(windows) { "onnxruntime.dll" } else { "libonnxruntime.so" });
    let model = std::fs::read(part("recognise.onnx")).map_err(|e| format!("The recognition isn't there: {e}"));
    reader::start(model.and_then(|model| Model::new(&library, &model, 0)));
}

/// Microsoft Edge, which comes with Windows, or Chrome.
fn browser() -> Option<PathBuf> {
    for program in ["Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe"] {
        for root in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(path) = std::env::var_os(root).map(|r| Path::new(&r).join(program)).filter(|p| p.exists()) {
                return Some(path);
            }
        }
    }
    let path = std::env::var_os("PATH")?;
    let folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let names = ["microsoft-edge", "google-chrome", "chromium"];
    names.iter().find_map(|name| folders.iter().map(|f| f.join(name)).find(|p| p.is_file()))
}

/// The app's window, as a process that ends when it closes, or None if a normal browser tab was opened.
fn open_window(address: &str) -> Option<Child> {
    if let Some(program) = browser() {
        let window = Command::new(program)
            .arg(format!("--app={address}"))
            .arg(format!("--user-data-dir={}", folder().join("window").display()))
            .args(["--window-size=960,1000", "--no-first-run", "--no-default-browser-check"])
            .args(["--disable-background-mode", "--disable-extensions"])
            .args(std::env::var("ADH_BROWSER_ARGS").unwrap_or_default().split_whitespace())
            .spawn();
        match window {
            Ok(window) => return Some(window),
            Err(e) => note(&format!("The window didn't open: {e}")),
        }
    }
    let opened = if cfg!(windows) {
        Command::new("rundll32").args(["url.dll,FileProtocolHandler", address]).spawn()
    } else {
        Command::new("xdg-open").arg(address).spawn()
    };
    if let Err(e) = opened {
        note(&format!("No browser opened: {e}"));
    }
    None
}

/// The address of the app if it is running.
fn already_open(running: &Path) -> Option<String> {
    let kept: Value = serde_json::from_slice(&std::fs::read(running).ok()?).ok()?;
    let address = kept["url"].as_str()?;
    let answer = highlighter::request("GET", address, &[], None, 2).ok()?;
    String::from_utf8_lossy(&answer.body).contains(highlighter::NAME).then(|| address.to_owned())
}

fn main() {
    let options: Vec<String> = std::env::args().skip(1).collect();
    move_in();
    let running = folder().join("running.json");
    if let Some(address) = already_open(&running) {
        open_window(&address);
        return;
    }
    keep_log();
    highlighter::use_pdf_library(&part(if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" }));
    let app = App::new(Arc::new(Computer), Addresses::default());
    // Another program may have that port.
    let server = match Server::start(app.clone(), PORT).or_else(|_| Server::start(app.clone(), 0)) {
        Ok(server) => server,
        Err(e) => return note(&format!("The app couldn't start: {e}")),
    };
    std::thread::spawn(get_ready);
    if let Err(e) = std::fs::write(&running, json!({"url": server.address()}).to_string()) {
        note(&format!("The app's address wasn't written down: {e}"));
    }
    if let Some(at) = options.iter().position(|o| o == "--play") {
        for file in &options[at + 1..] {
            match std::fs::read(file) {
                Ok(scan) => scan.chunks(20).for_each(|part| app.pen.take(part)),
                Err(e) => note(&format!("{file}: {e}")),
            }
        }
    }
    let mut window = if options.iter().any(|o| o == "--no-window") { None } else { open_window(&server.address()) };
    let begun = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if begun.elapsed() < Duration::from_secs(30) {
            continue; // time to open
        }
        // The page asks for news at least every 20 seconds while it is open.
        let quiet = highlighter::lock(&app.asked).elapsed();
        let closed = window.as_mut().is_some_and(|w| !matches!(w.try_wait(), Ok(None)));
        if quiet > Duration::from_secs(if closed { 25 } else { 90 }) {
            break;
        }
    }
    app.pen.stop();
    std::thread::sleep(Duration::from_millis(500)); // let the pen go
    let _ = std::fs::remove_file(&running);
}
