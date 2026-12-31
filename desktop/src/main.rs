//! Analog to Digital Highlighter on a computer: the app in a window of its own.
//!
//! egui draws the window. No browser takes part, not even a hidden one.
//!
//! Options: --no-window, and --play FILE..., which takes in recorded scans as if the pen sent them.

#![windows_subsystem = "windows"]

#[cfg(windows)]
mod bluetooth;
#[cfg(windows)]
mod secrets;
mod look;
#[cfg(test)]
mod tests;
#[cfg(not(windows))]
mod trial;
mod window;
mod works;

use eframe::egui;
use highlighter::app::App;
use highlighter::server::Server;
use highlighter::{log::note, model::Model, reader, Addresses};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const PORT: u16 = 8766;

fn base() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share");
    std::env::var_os("LOCALAPPDATA").map_or_else(home, PathBuf::from)
}

fn folder() -> PathBuf {
    std::env::var_os("ADH_FOLDER").map_or_else(|| base().join("AnalogToDigitalHighlighter"), PathBuf::from)
}

struct Computer;

static WINDOW: OnceLock<egui::Context> = OnceLock::new();

/// Brings the window to the front, if there is one.
fn show_window() -> bool {
    let Some(window) = WINDOW.get() else { return false };
    window.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    window.send_viewport_cmd(egui::ViewportCommand::Focus);
    window.request_repaint();
    true
}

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

    fn show(&self) -> bool {
        show_window()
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

/// Up to version 0.4 the window was one of Microsoft Edge, or Chrome. The profile it had for that is still there, maybe
/// with what Edge copied into it from the person's account.
fn clear_out() {
    let old = folder().join("window");
    if old.exists() {
        if let Err(e) = std::fs::remove_dir_all(&old) {
            note(&format!("The browser's old folder is still there: {e}")); // in use, so the next time
        }
    }
}

/// Shows the window until it is closed.
fn open_window(app: Arc<App>) -> eframe::Result {
    let mut view = egui::ViewportBuilder::default()
        .with_title(highlighter::NAME)
        .with_app_id("AnalogToDigitalHighlighter")
        .with_inner_size([960.0, 860.0])
        .with_min_inner_size([360.0, 480.0]);
    match eframe::icon_data::from_png_bytes(include_bytes!("../../core/icon.png")) {
        Ok(icon) => view = view.with_icon(icon),
        Err(e) => note(&format!("No icon: {e}")),
    }
    let options = eframe::NativeOptions { viewport: view, centered: true, ..Default::default() };
    eframe::run_native(
        highlighter::NAME,
        options,
        Box::new(|made| {
            let _ = WINDOW.set(made.egui_ctx.clone());
            Ok(Box::new(window::Main::new(app, made.egui_ctx.clone())))
        }),
    )
}

/// Says what went wrong when there is no window to say it in.
fn complain(text: &str) {
    note(text);
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (text, title) = (wide(text), wide(highlighter::NAME));
        // SAFETY: both texts end with a zero and live until the box is closed.
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
    }
}

/// Has the app that is already running show its window.
fn already_open(running: &Path) -> bool {
    let read = || -> Option<Value> { serde_json::from_slice(&std::fs::read(running).ok()?).ok() };
    let Some(address) = read().and_then(|kept| kept["url"].as_str().map(str::to_owned)) else { return false };
    let Some((base, key)) = address.split_once("?key=") else { return false };
    // Windows lets only the program in front, which is this one, hand that on.
    #[cfg(windows)]
    // SAFETY: takes a number and has no other conditions.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
    }
    let answer = highlighter::request("POST", &format!("{base}api/show"), &[("X-Token", key)], Some(&json!({})), 2);
    answer.is_ok_and(|a| a.status == 200)
}

fn main() {
    let options: Vec<String> = std::env::args().skip(1).collect();
    move_in();
    let running = folder().join("running.json");
    let windowless = options.iter().any(|o| o == "--no-window");
    if !windowless && already_open(&running) {
        return;
    }
    keep_log();
    highlighter::use_pdf_library(&part(if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" }));
    let app = App::new(Arc::new(Computer), Addresses::default());
    // Another program may have that port.
    let server = match Server::start(app.clone(), PORT).or_else(|_| Server::start(app.clone(), 0)) {
        Ok(server) => server,
        Err(e) => return complain(&format!("The app couldn't start: {e}")),
    };
    std::thread::spawn(clear_out);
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
    if windowless {
        // Whoever uses it this way asks for news at least every 20 seconds.
        while highlighter::lock(&app.asked).elapsed() < Duration::from_secs(90) {
            std::thread::sleep(Duration::from_secs(1));
        }
    } else if let Err(e) = open_window(app.clone()) {
        complain(&format!("The window didn't open: {e}"));
    }
    app.pen.stop();
    std::thread::sleep(Duration::from_millis(500)); // let the pen go
    let _ = std::fs::remove_file(&running);
}
