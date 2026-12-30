//! What a Scanmarker Air sends over Bluetooth, taken in without Scanmarker's app.
//!
//! The pen sends no text. It sends each scan as a compressed black and white picture, between a
//! start and an end mark. The reader turns it into words. The last scans are also kept as they
//! came, to look into any that read badly.
//!
//! The Bluetooth connection itself is the device's part: a Link has start() and stop(), and calls
//! take() with what arrives and tell() when the connection changes.

use crate::reader;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SERVICE: &str = "7c6b5200-a002-b001-c001-0709147c6b52";
pub const FROM_PEN: &str = "7c6b5200-a002-b001-c003-0709147c6b52";
pub const NOT_FOUND: &str = "No pen found yet. Turn the pen on, and close the Scanmarker app on your phone and \
    computer, because the pen talks to one device at a time.";

// Two generations of pen mark the parts of what they send differently.
const STARTS: [&[u8]; 2] = [b"\xff\xff\xff\x00", b"\xff\xff\xff\x04\x00"];
const ENDS: [&[u8]; 2] = [b"\xff\xff\xff\x07", b"\xff\xff\xff\x04\x07"];
// Between scans the pen says how it is doing: its firmware's version, then its battery.
const REPORTS: [(&[u8], &[u8]); 2] =
    [(b"\xff\xff\xff\x02", b"\xff\xff\xff\x05"), (b"\xff\xff\xff\x04\x02", b"\xff\xff\xff\x04\x05")];
/// Time without data that ends a scan whose end mark got lost.
const QUIET: Duration = Duration::from_secs(2);
const LONGEST: usize = 2_000_000;
const KEEP: usize = 40;
const KEEP_OTHER: usize = 20;

fn holds(data: &[u8], marks: &[&[u8]]) -> bool {
    marks.iter().any(|m| memchr::memmem::find(data, m).is_some())
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Battery {
    level: u8, // percent
    charging: bool,
}

/// The battery in the last whole report in data. The second half of a report is about the battery:
/// a byte whose lowest two bits are 01 while it charges, then the percentage.
fn battery(data: &[u8]) -> Option<Battery> {
    REPORTS.iter().find_map(|(start, end)| {
        let from = memchr::memmem::rfind(data, start)? + start.len();
        let report = &data[from..from + memchr::memmem::find(&data[from..], end)?];
        match report[report.len() / 2..] {
            [flags, level @ 0..=100] => Some(Battery { level, charging: flags & 3 == 1 }),
            _ => None,
        }
    })
}

pub trait Link: Send + Sync {
    fn start(&self);
    fn stop(&self);
}

pub type Fits = Arc<dyn Fn(&str) -> f64 + Send + Sync>;

struct State {
    state: String, // off, looking, connected
    why: String,
    wanted: bool,
    scans: usize,
    lines: Vec<Value>, // what has been read, in order
    unread: usize,
    battery: Option<Battery>, // not known until the pen reports it
    other: Vec<String>,       // the last things the pen sent that are no scans
    version: i64,
    hand: String,
    fits: Option<Fits>, // how well a text fits the open book
}

#[derive(Default)]
struct Arriving {
    packets: Vec<(SystemTime, Vec<u8>)>,
    size: usize,
    last: Option<Instant>,
}

pub struct Pen {
    folder: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
    arriving: Mutex<Arriving>,
    todo: Mutex<Sender<Vec<u8>>>,
    pub link: OnceLock<Box<dyn Link>>,
}

fn recordings(folder: &Path) -> Vec<PathBuf> {
    let Ok(files) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut out: Vec<PathBuf> = files
        .flatten()
        .filter(|f| f.file_name().to_str().is_some_and(|n| n.starts_with("scan-") && n.ends_with(".json")))
        .map(|f| f.path())
        .collect();
    out.sort();
    out
}

impl Pen {
    pub fn new(folder: PathBuf) -> Arc<Self> {
        let (todo, scans) = channel::<Vec<u8>>();
        let pen = Arc::new(Pen {
            state: Mutex::new(State {
                state: "off".into(),
                why: String::new(),
                wanted: false,
                scans: recordings(&folder).len(),
                lines: Vec::new(),
                unread: 0,
                battery: None,
                other: Vec::new(),
                version: 0,
                hand: "left".into(),
                fits: None,
            }),
            folder,
            changed: Condvar::new(),
            arriving: Mutex::default(),
            todo: Mutex::new(todo),
            link: OnceLock::new(),
        });
        // Both threads end when the pen is no longer there.
        let me = Arc::downgrade(&pen);
        std::thread::spawn(move || {
            for data in scans {
                let Some(pen) = me.upgrade() else { return };
                pen.read(&data);
            }
        });
        let me = Arc::downgrade(&pen);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            let Some(pen) = me.upgrade() else { return };
            if crate::lock(&pen.arriving).last.is_some_and(|last| last.elapsed() > QUIET) {
                pen.save();
            }
        });
        pen
    }

    fn change(&self, how: impl FnOnce(&mut State)) {
        let mut state = crate::lock(&self.state);
        how(&mut state);
        state.version += 1;
        self.changed.notify_all();
    }

    /// seen and wait: answer only once something is new since version seen, or after so many seconds.
    pub fn status(&self, after: usize, seen: i64, wait: f64) -> Value {
        let wait = Duration::from_secs_f64(wait.clamp(0.0, 25.0));
        let (s, _) = self
            .changed
            .wait_timeout_while(crate::lock(&self.state), wait, |s| s.version == seen)
            .unwrap_or_else(|e| e.into_inner());
        let battery = s.battery.map(|b| json!({"level": b.level, "charging": b.charging}));
        json!({"state": s.state, "battery": battery, "why": s.why, "scans": s.scans,
               "lines": s.lines.get(after..).unwrap_or(&[]), "read": s.lines.len(), "hand": s.hand, "reading": s.unread > 0, "version": s.version})
    }

    pub fn tell(&self, state: &str, why: &str) {
        let now = crate::lock(&self.state);
        if now.state != state || now.why != why {
            drop(now);
            self.change(|s| {
                s.state = state.into();
                s.why = why.into();
                if state != "connected" {
                    s.battery = None;
                }
            });
        }
    }

    pub fn wanted(&self) -> bool {
        crate::lock(&self.state).wanted
    }

    pub fn set_hand(&self, hand: &str) {
        crate::lock(&self.state).hand = hand.into();
    }

    pub fn set_fits(&self, fits: Fits) {
        crate::lock(&self.state).fits = Some(fits);
    }

    fn read(&self, data: &[u8]) {
        let (hand, fits) = {
            let state = crate::lock(&self.state);
            (state.hand.clone(), state.fits.clone())
        };
        let begun = Instant::now();
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            reader::words(data, &hand, fits.as_deref().map(|f| f as reader::Fits))
        }));
        let line = match read {
            Ok(Ok((text, sure))) => json!({"text": text, "sure": crate::round(sure, 2),
                                           "took": crate::round(begun.elapsed().as_secs_f64(), 3)}),
            Ok(Err(why)) => json!({"text": "", "why": why.0}),
            Err(_) => json!({"text": "", "why": "Something went wrong while reading that scan. Scan it again."}),
        };
        self.change(|s| {
            s.lines.push(line);
            s.unread -= 1;
        });
    }

    pub fn start(&self) {
        if !std::mem::replace(&mut crate::lock(&self.state).wanted, true) {
            self.tell("looking", "");
            if let Some(link) = self.link.get() {
                link.start();
            }
        }
    }

    pub fn stop(&self) {
        if std::mem::replace(&mut crate::lock(&self.state).wanted, false) {
            if let Some(link) = self.link.get() {
                link.stop();
            }
            self.save();
            self.tell("off", "");
        }
    }

    // ---- one scan ----

    /// Takes in what the pen sent. A mark can be cut in two by the end of a packet.
    pub fn take(&self, data: &[u8]) {
        let (done, battery) = {
            let mut now = crate::lock(&self.arriving);
            if now.size < LONGEST {
                now.packets.push((SystemTime::now(), data.to_vec()));
                now.size += data.len();
            }
            now.last = Some(Instant::now());
            let from = now.packets.len().saturating_sub(3);
            let tail: Vec<u8> = now.packets[from..].iter().flat_map(|p| p.1.iter().copied()).collect();
            (holds(&tail, &ENDS), battery(&tail))
        };
        if battery.is_some() && crate::lock(&self.state).battery != battery {
            self.change(|s| s.battery = battery);
        }
        if done {
            self.save();
        }
    }

    fn save(&self) {
        let packets = std::mem::take(&mut *crate::lock(&self.arriving)).packets;
        let data: Vec<u8> = packets.iter().flat_map(|p| p.1.iter().copied()).collect();
        if !holds(&data, &STARTS) {
            if !data.is_empty() {
                let other = &mut crate::lock(&self.state).other;
                other.push(crate::hex(&data[..data.len().min(200)]));
                let extra = other.len().saturating_sub(KEEP_OTHER);
                other.drain(..extra);
            }
            return;
        }
        let mut number = 0;
        self.change(|s| {
            s.unread += 1;
            s.scans += 1;
            number = s.scans;
        });
        let _ = crate::lock(&self.todo).send(data);
        let begun = packets[0].0;
        let times: Vec<Value> = packets
            .iter()
            .map(|(at, d)| {
                let after = at.duration_since(begun).unwrap_or_default().as_secs_f64();
                json!([crate::round(after, 4), crate::hex(d)])
            })
            .collect();
        let name = format!("scan-{}-{number:04}.json", begun.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis());
        let kept = std::fs::create_dir_all(&self.folder)
            .and_then(|_| std::fs::write(self.folder.join(name), json!({ "packets": times }).to_string()));
        if let Err(e) = kept {
            crate::log::note(&format!("The scan wasn't recorded: {e}"));
        }
        let files = recordings(&self.folder);
        for old in &files[..files.len().saturating_sub(KEEP)] {
            let _ = std::fs::remove_file(old);
        }
    }

    pub fn recording(&self) -> Value {
        let files = recordings(&self.folder);
        let other = json!({"name": "between scans", "other": crate::lock(&self.state).other});
        files[files.len().saturating_sub(KEEP)..]
            .iter()
            .filter_map(|path| {
                let kept: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
                Some(json!({"name": path.file_name()?.to_str()?, "packets": kept["packets"]}))
            })
            .chain([other])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(level: u8, charging: bool) -> Option<Battery> {
        Some(Battery { level, charging })
    }

    #[test]
    fn battery_reports_of_both_kinds_of_pen() {
        assert_eq!(battery(b"\xff\xff\xff\x02\x01\x05\x00\x50\xff\xff\xff\x05"), seen(80, false));
        assert_eq!(battery(b"\xff\xff\xff\x04\x02\x01\x05\x00\x50\xff\xff\xff\x04\x05"), seen(80, false));
        assert_eq!(battery(b"\xff\xff\xff\x04\x02\x01\x05\x01\x07\xff\xff\xff\x04\x05"), seen(7, true));
        assert_eq!(battery(b"\xff\xff\xff\x04\x02\x01\x05\x02\x64\xff\xff\xff\x04\x05"), seen(100, false));
        // The newest counts, and what can't be a battery doesn't.
        let two = b"\xff\xff\xff\x02\x01\x05\x00\x50\xff\xff\xff\x05\xff\xff\xff\x02\x01\x05\x00\x4f\xff\xff\xff\x05";
        assert_eq!(battery(two), seen(79, false));
        assert_eq!(battery(b"\xff\xff\xff\x02\x01\x05\x00\xc8\xff\xff\xff\x05"), None);
        assert_eq!(battery(b"\xff\xff\xff\x02\x01\x05\x00"), None);
        assert_eq!(battery(b"\xff\xff\xff\x02\xff\xff\xff\x05"), None);
    }

    #[test]
    fn recorded_scans_hold_no_battery() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/data");
        for name in ["left1", "left2", "left3", "right1", "right2", "right3"] {
            let scan = std::fs::read(folder.join(name).with_extension("scan")).unwrap();
            assert_eq!(battery(&scan), None, "{name}");
        }
    }

    #[test]
    fn the_battery_is_known_while_the_pen_is_connected() {
        let pen = Pen::new(std::env::temp_dir().join("adh-no-recordings"));
        let level = || pen.status(0, -1, 0.0)["battery"].clone();
        pen.tell("connected", "");
        assert_eq!(level(), Value::Null);
        // Cut in two by the end of a packet
        pen.take(b"\xff\xff\xff\x04\x02\x01\x05\x01");
        pen.take(b"\x2a\xff\xff\xff\x04\x05");
        assert_eq!(level(), json!({"level": 42, "charging": true}));
        pen.save();
        assert_eq!(pen.recording()[0]["other"], json!(["ffffff04020105012affffff0405"]));
        assert_eq!(pen.status(0, -1, 0.0)["scans"], 0);
        pen.tell("looking", "gone");
        assert_eq!(level(), Value::Null);
    }
}
