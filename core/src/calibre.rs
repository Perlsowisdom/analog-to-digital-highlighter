//! calibre on the same computer. Its own code does the work, through the program calibre-debug
//! that comes with it, so calibre's viewer finds the highlights where it keeps its own.

use crate::app::{problem, Device, Item, Problem, Rows};
use crate::matcher::{Book, Kind};
use crate::net::string;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCRIPT: &str = include_str!("calibre.py");
/// A big book on a slow disk takes a while.
const LONGEST: Duration = Duration::from_secs(180);

pub struct Calibre {
    pub device: Arc<dyn Device>,
}

/// calibre-debug, where calibre's installer puts it or on the PATH.
fn program() -> Option<PathBuf> {
    let name = if cfg!(windows) { "calibre-debug.exe" } else { "calibre-debug" };
    let installed = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os);
    let installed = installed.map(|root| Path::new(&root).join("Calibre2"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    installed.chain(std::env::split_paths(&path)).map(|folder| folder.join(name)).find(|p| p.is_file())
}

/// Runs a program without a window, up to a time. Whether it ended well.
fn run(mut command: Command) -> std::io::Result<bool> {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let begun = Instant::now();
    loop {
        if let Some(ended) = child.try_wait()? {
            return Ok(ended.success());
        }
        if begun.elapsed() > LONGEST {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("it took too long"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Calibre {
    pub fn ready(&self) -> Value {
        match program() {
            Some(_) => json!({"ready": true}),
            None => json!({"ready": false, "why": "calibre isn't installed on this computer."}),
        }
    }

    fn ask(&self, question: Value) -> Result<Value, Problem> {
        let program = program().ok_or_else(|| problem("calibre isn't installed on this computer."))?;
        let folder = self.device.folder().join("calibre");
        let id = crate::hex(&crate::server::random::<8>()?);
        let (script, file) = (folder.join("highlights.py"), folder.join(format!("{id}.json")));
        let written = std::fs::create_dir_all(&folder)
            .and_then(|_| std::fs::write(&script, SCRIPT))
            .and_then(|_| std::fs::write(&file, question.to_string()));
        written.map_err(|e| Problem::Wrong(format!("The question for calibre wasn't written: {e}")))?;
        let mut command = Command::new(program);
        command.arg("--exec-file").arg(&script).arg("--").arg(&file);
        let ended = run(command);
        let answer = std::fs::read(&file).ok().and_then(|data| serde_json::from_slice::<Value>(&data).ok());
        let _ = std::fs::remove_file(&file);
        let failed = |why: &str| {
            crate::log::note(&format!("calibre: {why}"));
            problem("calibre didn't answer. Open calibre once to see that it works, and try again.")
        };
        match (ended, answer) {
            (Err(e), _) => Err(failed(&e.to_string())),
            (Ok(true), Some(answer)) if answer["error"].is_null() => Ok(answer),
            (_, Some(answer)) if !answer["error"].is_null() => Err(failed(&string(&answer["more"]))),
            _ => Err(failed("it ended without an answer")),
        }
    }

    pub fn books(&self) -> Result<Vec<Value>, Problem> {
        let Value::Array(mut out) = self.ask(json!({"do": "books"}))? else { return Ok(Vec::new()) };
        out.sort_by_cached_key(|b| (string(&b["title"]).to_lowercase(), string(&b["format"])));
        Ok(out)
    }

    /// book_id: the path of the book's file in calibre's library.
    pub fn read(&self, book_id: &str) -> Result<Vec<u8>, Problem> {
        std::fs::read(book_id).map_err(|_| problem("That book's file isn't in calibre anymore. Load the list again."))
    }

    pub fn send(&self, book_id: &str, book: &Book, items: &[Item]) -> Result<Rows, Problem> {
        let Kind::Epub(epub) = &book.kind else {
            return Err(problem("calibre only takes placed highlights for EPUB books, and this one is a PDF."));
        };
        let spans: Vec<_> = items.iter().map(|item| book.locate(&item.quote, Some(item.near))).collect();
        let mut rows: Rows = items.iter().map(|item| ("lost", item.quote.clone())).collect();
        let placed = items.iter().zip(&spans).filter_map(|(item, span)| {
            let span = span.as_ref()?;
            let section = &book.sections[span.section];
            Some(json!({
                "file": epub.files[span.section],
                "start": span.start,
                "exact": section.raw[span.start..span.end].iter().collect::<String>(),
                "quote": book.quote(span),
                "note": item.note,
                "was": item.was,
                "chapter": section.title,
            }))
        });
        let placed: Vec<Value> = placed.collect();
        if placed.is_empty() {
            return Ok(rows);
        }
        let answer = self.ask(json!({"do": "send", "id": book_id, "items": placed}))?;
        if answer["gone"] == true {
            return Err(problem("That book isn't in calibre anymore. Choose it again."));
        }
        let results = answer["rows"].as_array().into_iter().flatten();
        let asked = rows.iter_mut().zip(&spans).filter(|(_, span)| span.is_some());
        for ((row, _), result) in asked.zip(results) {
            row.0 = match result.as_str() {
                Some("sent") => "sent",
                Some("noted") => "noted",
                Some("already") => "already",
                Some("lost") => "lost",
                _ => "failed",
            };
        }
        Ok(rows)
    }
}
