//! The open books: the lines that were scanned, the highlights they make, and where those go.
//! This does for the window what the script of core/page.html does on a phone. A change to one belongs in the other.

use highlighter::text::plain;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

/// How long scanning has to pause before a certain highlight is sent by itself, in seconds.
pub const PAUSE: u64 = 15;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Service {
    Zotero,
    Readwise,
    BookFusion,
    Calibre,
}

use Service::*;

pub const SERVICES: [Service; 4] = [Zotero, Readwise, BookFusion, Calibre];
/// Where books come from.
pub const SOURCES: [Service; 3] = [Zotero, BookFusion, Calibre];

impl Service {
    pub fn key(self) -> &'static str {
        match self {
            Zotero => "zotero",
            Readwise => "readwise",
            BookFusion => "bookfusion",
            Calibre => "calibre",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Zotero => "Zotero",
            Readwise => "Readwise",
            BookFusion => "BookFusion",
            Calibre => "calibre",
        }
    }

    pub fn of(key: &str) -> Option<Self> {
        SERVICES.into_iter().find(|s| s.key() == key)
    }

    /// On this computer, through the program itself: there is nothing to sign in to.
    pub fn here(self) -> bool {
        matches!(self, Zotero | Calibre)
    }

    /// Highlights can't be placed in a PDF everywhere.
    pub fn takes(self, book: &Book) -> bool {
        book.format != "PDF" || !matches!(self, BookFusion | Calibre)
    }
}

pub fn many(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Book {
    /// The key of a service, or file.
    pub from: String,
    pub id: String,
    pub title: String,
    pub author: String,
    pub format: String,
}

impl Book {
    pub fn read(from: &str, v: &Value) -> Self {
        Book { from: from.into(), id: text(&v["id"]), title: text(&v["title"]), author: text(&v["author"]), format: text(&v["format"]) }
    }

    pub fn write(&self) -> Value {
        json!({"from": self.from, "id": self.id, "title": self.title, "author": self.author, "format": self.format})
    }

    pub fn key(&self) -> String {
        format!("{}:{}", self.from, self.id)
    }

    pub fn about(&self) -> String {
        [&self.author, &self.format].into_iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(", ")
    }

    pub fn fits(&self, search: &str) -> bool {
        let own = plain(&format!("{} {}", self.title, self.author));
        plain(search).split(' ').all(|w| own.contains(w))
    }
}

/// The same book in another app: most words of the title in common.
pub fn twin<'a>(list: &[&'a Book], title: &str) -> Option<&'a Book> {
    let words = |t: &str| plain(t).split(' ').filter(|w| w.chars().count() > 2).map(str::to_owned).collect::<HashSet<_>>();
    let want = words(title);
    let (mut best, mut top) = (None, 0.75);
    for book in list {
        let has = words(&book.title);
        let both = want.intersection(&has).count() as f64;
        let score = both / want.len().min(has.len()).max(1) as f64 - want.len().abs_diff(has.len()) as f64 * 0.01;
        if score > top {
            (best, top) = (Some(*book), score);
        }
    }
    best
}

#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub id: u64,
    pub text: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Place {
    pub section: i64,
    pub start: i64,
    pub end: i64,
    pub quote: String,
    pub before: String,
    pub after: String,
    pub label: String,
    pub near: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Found,
    Review,
    Missing,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Hit {
    /// Every number this highlight has had. A search can join two into one.
    pub ids: Vec<u64>,
    pub status: Status,
    pub certain: bool,
    pub scan: String,
    pub lines: Vec<u64>,
    pub places: Vec<Place>,
    pub note: String,
    /// The place that was chosen by hand.
    pub at: Option<usize>,
    pub sent: bool,
    pub failed: bool,
    pub gone: bool,
    /// Which books it reached, and the note that went along.
    pub went: Vec<(Service, String)>,
    pub told: String,
    pub note_failed: bool,
}

impl Hit {
    fn read(v: &Value, lines: &[Line]) -> Self {
        let place = |p: &Value| Place {
            section: p["section"].as_i64().unwrap_or(0),
            start: p["start"].as_i64().unwrap_or(0),
            end: p["end"].as_i64().unwrap_or(0),
            quote: text(&p["quote"]),
            before: text(&p["before"]),
            after: text(&p["after"]),
            label: text(&p["label"]),
            near: p["near"].as_f64().unwrap_or(0.0),
        };
        let numbers = v["lines"].as_array().into_iter().flatten().filter_map(Value::as_u64);
        Hit {
            status: match v["status"].as_str() {
                Some("found") => Status::Found,
                Some("review") => Status::Review,
                _ => Status::Missing,
            },
            certain: v["certain"] == true,
            scan: text(&v["scan"]),
            lines: numbers.filter_map(|n| Some(lines.get(n as usize)?.id)).collect(),
            places: v["places"].as_array().into_iter().flatten().map(place).collect(),
            ..Hit::missing(Vec::new(), String::new())
        }
    }

    fn missing(ids: Vec<u64>, scan: String) -> Self {
        Hit {
            ids,
            status: Status::Missing,
            certain: false,
            scan,
            lines: Vec::new(),
            places: Vec::new(),
            note: String::new(),
            at: None,
            sent: false,
            failed: false,
            gone: false,
            went: Vec::new(),
            told: String::new(),
            note_failed: false,
        }
    }

    pub fn place(&self) -> Option<&Place> {
        match self.at {
            Some(at) => self.places.get(at),
            None if self.status == Status::Found => self.places.first(),
            None => None,
        }
    }

    pub fn sendable(&self) -> bool {
        !self.gone && !self.sent && self.place().is_some()
    }

    /// Whether it can go without anyone pressing Send.
    pub fn by_itself(&self) -> bool {
        self.sendable() && self.certain && !self.failed
    }

    fn overlaps(&self, other: &Hit) -> bool {
        let (Some(a), Some(b)) = (self.places.first(), other.places.first()) else { return false };
        a.section == b.section && a.start < b.end && b.start < a.end
    }

    /// What stays the same when a search draws up the highlights again.
    fn spots(&self) -> Vec<(u64, i64)> {
        self.place().map_or(Vec::new(), |p| self.lines.iter().map(|l| (*l, p.start)).collect())
    }

    fn note_waits(&self) -> bool {
        self.sent && !self.gone && !self.note_failed && self.place().is_some() && self.note != self.told
    }
}

/// Where the highlights of a book go in one app.
#[derive(Clone, PartialEq, Debug)]
pub struct Target {
    pub on: bool,
    /// Which book there: empty for Readwise's own list.
    pub id: Option<String>,
    /// Whether the app has looked for the book there.
    pub looked: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub service: Service,
    pub id: String,
    pub busy: bool,
    pub error: bool,
    pub says: String,
    /// The highlights that didn't get there.
    pub bad: Vec<String>,
}

pub struct Sending {
    pub rows: Vec<Row>,
    pub busy: bool,
    pub count: usize,
    items: Value,
    spots: Vec<Vec<(u64, i64)>>,
    results: Vec<Vec<String>>,
}

pub struct Work {
    pub book: Book,
    pub lines: Vec<Line>,
    pub hits: Vec<Hit>,
    pub to: BTreeMap<Service, Target>,
    /// A search is going on, and another has to follow it.
    pub busy: bool,
    more: bool,
    searched: Vec<Line>,
    pub why: String,
    /// Why the app didn't send by itself.
    pub held: String,
    pub sending: Option<Sending>,
    pub noting: bool,
    pub send_at: Option<Instant>,
    /// Lines that came out of files, so that the same file can come again with more in it.
    filed: HashSet<String>,
    newest: u64,
}

impl Work {
    pub fn new(book: Book, to: &Value) -> Self {
        let read = |(key, t): (&String, &Value)| {
            let id = t["id"].as_str().map(str::to_owned);
            Some((Service::of(key)?, Target { on: t["on"] == true, looked: id.is_some(), id }))
        };
        Work {
            book,
            lines: Vec::new(),
            hits: Vec::new(),
            to: to.as_object().into_iter().flatten().filter_map(read).collect(),
            busy: false,
            more: false,
            searched: Vec::new(),
            why: String::new(),
            held: String::new(),
            sending: None,
            noting: false,
            send_at: None,
            filed: HashSet::new(),
            newest: 0,
        }
    }

    fn number(&mut self) -> u64 {
        self.newest += 1;
        self.newest
    }

    fn line(&mut self, text: impl Into<String>) -> Line {
        Line { id: self.number(), text: text.into() }
    }

    pub fn add(&mut self, texts: impl IntoIterator<Item = String>) {
        for text in texts {
            let line = self.line(text);
            self.lines.push(line);
        }
    }

    /// The question for a search, or None if one is going on, which another will then follow.
    pub fn begin_search(&mut self) -> Option<Value> {
        if self.busy {
            self.more = true;
            return None;
        }
        self.busy = true;
        self.why.clear();
        self.searched = self.lines.clone();
        let all: Vec<&str> = self.lines.iter().map(|l| l.text.as_str()).collect();
        Some(json!({"from": self.book.from, "id": self.book.id, "text": all.join("\n")}))
    }

    /// Takes in what a search found, and says whether another has to follow.
    pub fn end_search(&mut self, found: Result<Value, String>) -> bool {
        self.busy = false;
        match found {
            Ok(rows) => {
                let lines = std::mem::take(&mut self.searched);
                let mut hits: Vec<Hit> = rows.as_array().into_iter().flatten().map(|r| Hit::read(r, &lines)).collect();
                let old = std::mem::take(&mut self.hits);
                for hit in &old {
                    carry(hit, &mut hits);
                }
                for hit in &mut hits {
                    if hit.ids.is_empty() {
                        hit.ids.push(self.number());
                    }
                }
                // Typed since, so the next search finds it.
                let known: HashSet<u64> = lines.iter().map(|l| l.id).collect();
                hits.extend(old.into_iter().filter(|h| !h.lines.iter().any(|l| known.contains(l))));
                self.hits = hits;
            }
            Err(why) => self.why = why,
        }
        std::mem::take(&mut self.more)
    }

    pub fn live(&self) -> impl DoubleEndedIterator<Item = &Hit> {
        self.hits.iter().filter(|h| !h.gone)
    }

    pub fn ready(&self) -> usize {
        self.hits.iter().filter(|h| h.sendable()).count()
    }

    pub fn hit(&self, id: u64) -> Option<&Hit> {
        self.live().find(|h| h.ids.contains(&id))
    }

    pub fn hit_mut(&mut self, id: u64) -> Option<&mut Hit> {
        self.hits.iter_mut().find(|h| !h.gone && h.ids.contains(&id))
    }

    /// The words of a highlight come from whole lines, and a line can hold words of two highlights.
    fn own_lines(&self, id: u64) -> Vec<u64> {
        let Some(hit) = self.hit(id) else { return Vec::new() };
        let shared = |l: &u64| self.live().any(|h| !h.ids.contains(&id) && h.lines.contains(l));
        self.lines.iter().map(|l| l.id).filter(|l| hit.lines.contains(l) && !shared(l)).collect()
    }

    /// Takes a highlight away. What comes back brings it back with restore.
    pub fn remove(&mut self, id: u64) -> Vec<Line> {
        let own = self.own_lines(id);
        if let Some(hit) = self.hit_mut(id) {
            hit.gone = true;
        }
        let mut was = Vec::new();
        for line in self.lines.iter_mut().filter(|l| own.contains(&l.id)) {
            was.push(line.clone());
            line.text.clear(); // an empty line keeps its neighbours apart
        }
        was
    }

    /// The highlight itself has to come along, because a search can have dropped it.
    pub fn restore(&mut self, hit: Hit, was: Vec<Line>) {
        for old in was {
            if let Some(line) = self.lines.iter_mut().find(|l| l.id == old.id) {
                line.text = old.text;
            }
        }
        self.hits.retain(|h| !h.ids.iter().any(|id| hit.ids.contains(id)));
        self.hits.push(hit);
    }

    /// Adds typed words, in place of a highlight's own if there is one.
    pub fn type_in(&mut self, words: &str, instead_of: Option<u64>) {
        let texts = std::iter::once("").chain(words.split('\n')).chain([""]);
        let fresh: Vec<Line> = texts.map(|t| self.line(t.trim_end_matches('\r'))).collect();
        let ids: Vec<u64> = fresh.iter().map(|l| l.id).collect();
        let old = instead_of.and_then(|id| Some((self.hit(id)?.clone(), self.remove(id))));
        let first = old.as_ref().and_then(|(_, was)| was.first()).map(|l| l.id);
        let at = self.lines.iter().position(|l| Some(l.id) == first).unwrap_or(self.lines.len());
        self.lines.splice(at..at, fresh);
        // The highlight stays, with its note, until the new words are found.
        if let Some((hit, _)) = old {
            self.hits.push(Hit { note: hit.note, lines: ids, ..Hit::missing(hit.ids, words.into()) });
        }
    }

    /// Adds the text file of a pen, or says why not.
    pub fn file(&mut self, data: &[u8]) -> Result<(), &'static str> {
        if data.len() > 1_000_000 {
            return Err("That file is too long to be scans.");
        }
        let text = decoded(data);
        if text.contains('\0') {
            return Err("That isn't a text file.");
        }
        // A pen adds to its file, so the same file comes again with more in it.
        let text = text.replace("\r\n", "\n");
        let lines: Vec<&str> =
            text.split(['\r', '\n', '\x0c']).map(str::trim).map(|l| if self.filed.contains(l) { "" } else { l }).collect();
        let fresh: Vec<String> = lines.iter().filter(|l| !l.is_empty()).map(|l| l.to_string()).collect();
        if fresh.is_empty() {
            return Err(if text.trim().is_empty() { "That file is empty." } else { "Nothing new in that file." });
        }
        let size = |all: &mut dyn Iterator<Item = &str>| all.map(|t| t.chars().count() + 1).sum::<usize>();
        if size(&mut self.lines.iter().map(|l| l.text.as_str())) + size(&mut fresh.iter().map(String::as_str)) > 190_000 {
            return Err("That is too much text at once. Split the file.");
        }
        self.filed.extend(fresh);
        self.add(std::iter::once("").chain(lines).chain([""]).map(str::to_owned).collect::<Vec<_>>());
        Ok(())
    }

    /// Settles which book in that app the highlights go to. all: the books there.
    pub fn aim(&mut self, service: Service, all: &[Book]) {
        let some: Vec<&Book> = all.iter().filter(|b| service.takes(b)).collect();
        let to = self.to.entry(service).or_insert(Target { on: true, id: None, looked: false });
        let lost = to.id.as_ref().is_some_and(|id| !id.is_empty() && !some.iter().any(|b| b.id == *id));
        if to.looked && !lost {
            return;
        }
        to.looked = true;
        to.id = if self.book.from == service.key() && service.takes(&self.book) {
            Some(self.book.id.clone())
        } else if let Some(book) = twin(&some, &self.book.title) {
            Some(book.id.clone())
        } else {
            (service == Readwise).then(String::new)
        };
    }

    pub fn goes_to(&self, service: Service) -> Option<&str> {
        self.to.get(&service).filter(|t| t.on)?.id.as_deref()
    }

    /// What is kept for the next time.
    pub fn targets(&self) -> Value {
        let some = self.to.iter().filter(|(_, t)| t.looked);
        Value::Object(some.map(|(s, t)| (s.key().to_owned(), json!({"on": t.on, "id": t.id}))).collect())
    }

    /// Begins to send to these books. quiet: only what goes by itself.
    pub fn begin_sending(&mut self, to: Vec<(Service, String)>, quiet: bool) {
        let hits: Vec<&Hit> = self.hits.iter().filter(|h| if quiet { h.by_itself() } else { h.sendable() }).collect();
        let item = |h: &&Hit| {
            let place = h.place()?;
            let mut item = json!({"quote": place.quote, "near": place.near, "note": h.note});
            if !h.note.is_empty() {
                item["was"] = "".into();
            }
            Some(item)
        };
        let row = |(service, id)| Row { service, id, busy: true, error: false, says: "Waiting…".into(), bad: Vec::new() };
        self.sending = Some(Sending {
            rows: to.into_iter().map(row).collect(),
            busy: true,
            count: hits.len(),
            items: hits.iter().filter_map(item).collect(),
            spots: hits.iter().map(|h| h.spots()).collect(),
            results: vec![Vec::new(); hits.len()],
        });
        self.held.clear();
        self.add([String::new()]); // what is scanned next is a new highlight
    }

    fn order(&self, (service, id): (Service, &str), items: Value) -> Value {
        json!({"to": service.key(), "id": id, "from": self.book.from, "from_id": self.book.id, "title": self.book.title,
               "author": self.book.author, "items": items})
    }

    /// What to send to the app in that row, or None after the last.
    pub fn send_row(&mut self, n: usize) -> Option<Value> {
        let row = self.sending.as_mut()?.rows.get_mut(n)?;
        row.says = if row.service == Zotero {
            "Sending. If Zotero asks for permission, choose “Always Allow”.".into()
        } else {
            "Sending…".into()
        };
        let (service, id) = (row.service, row.id.clone());
        let items = self.sending.as_ref()?.items.clone();
        Some(self.order((service, &id), items))
    }

    /// Takes in what became of a row.
    pub fn row_sent(&mut self, n: usize, got: Result<Value, String>) {
        let Some(sending) = &mut self.sending else { return };
        let row = &mut sending.rows[n];
        row.busy = false;
        match got {
            Ok(got) => {
                let got = got.as_array().cloned().unwrap_or_default();
                let count = |kinds: &[&str]| got.iter().filter(|x| kinds.contains(&x["result"].as_str().unwrap_or(""))).count();
                let says = [(&["sent"][..], "added"), (&["already", "noted"], "already there"),
                            (&["lost"], "not in that copy of the book"), (&["failed"], "refused")];
                let says: Vec<String> =
                    says.iter().map(|(kinds, what)| (count(kinds), what)).filter(|s| s.0 > 0).map(|(n, what)| format!("{n} {what}")).collect();
                row.says = says.join(", ") + ".";
                for kind in ["lost", "failed"] {
                    row.bad.extend(got.iter().filter(|x| x["result"] == kind).map(|x| text(&x["quote"])));
                }
                for (all, x) in sending.results.iter_mut().zip(&got) {
                    all.push(text(&x["result"]));
                }
            }
            Err(why) => {
                (row.error, row.says) = (true, why);
                sending.results.iter_mut().for_each(|all| all.push("failed".into()));
            }
        }
    }

    /// Marks the highlights. Sent is what reached an app and that no app has to be asked for again.
    pub fn all_sent(&mut self) {
        let Some(sending) = &mut self.sending else { return };
        sending.busy = false;
        type Fate = (bool, String, Vec<(Service, String)>);
        let mut fates: HashMap<(u64, i64), Fate> = HashMap::new();
        for (i, (spots, results)) in sending.spots.iter().zip(&sending.results).enumerate() {
            let done = !results.iter().any(|r| r == "failed") && results.iter().any(|r| r != "lost");
            let there = sending.rows.iter().zip(results).filter(|(row, r)| !row.error && *r != "lost");
            let went: Vec<_> = there.map(|(row, _)| (row.service, row.id.clone())).collect();
            for spot in spots {
                fates.insert(*spot, (done, text(&sending.items[i]["note"]), went.clone()));
            }
        }
        for hit in &mut self.hits {
            let tried: Vec<&Fate> = hit.spots().iter().filter_map(|s| fates.get(s)).collect();
            if let Some((_, told, went)) = tried.first() {
                hit.sent = tried.iter().any(|f| f.0);
                hit.failed = !hit.sent;
                (hit.told, hit.went) = (told.clone(), went.clone());
            }
        }
    }

    /// A note that was written after its highlight was sent: the highlight's number, the note, and what to send.
    pub fn waiting_note(&self) -> Option<(u64, String, Vec<(Service, Value)>)> {
        let hit = self.hits.iter().find(|h| h.note_waits())?;
        let place = hit.place()?;
        let item = json!([{"quote": place.quote, "near": place.near, "note": hit.note, "was": hit.told}]);
        let orders = hit.went.iter().map(|(service, id)| (*service, self.order((*service, id), item.clone()))).collect();
        Some((*hit.ids.first()?, hit.note.clone(), orders))
    }

    pub fn note_sent(&mut self, id: u64, note: String, well: bool) {
        // A search may have drawn it up again.
        for hit in self.hits.iter_mut().filter(|h| h.ids.contains(&id)) {
            if well {
                hit.told = note.clone();
            } else {
                hit.note_failed = true;
            }
        }
    }
}

/// The same highlight after another search, perhaps grown by a line, keeps its note and what was decided.
fn carry(old: &Hit, hits: &mut [Hit]) {
    let near = |h: &Hit| h.lines.iter().any(|l| old.lines.contains(l));
    let Some(at) = hits.iter().position(|h| near(h) && h.overlaps(old)).or_else(|| hits.iter().position(near)) else { return };
    let new = &mut hits[at];
    new.ids.extend(&old.ids);
    if !old.note.is_empty() {
        new.note = if new.note.is_empty() { old.note.clone() } else { format!("{}\n{}", new.note, old.note) };
    }
    if new.places.len() == old.places.len() && new.scan == old.scan {
        if new.status == old.status {
            new.at = old.at;
        }
        (new.sent, new.failed, new.gone, new.note_failed) = (old.sent, old.failed, old.gone, old.note_failed);
        (new.went, new.told) = (old.went.clone(), old.told.clone());
    }
}

/// The text of a pen's file. Each maker writes them in its own encoding.
fn decoded(data: &[u8]) -> String {
    let wide = |data: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = data.chunks_exact(2).map(|b| read([b[0], b[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    let all = match data {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [a, 0, ..] if *a != 0 => wide(data, u16::from_le_bytes),
        [0, b, ..] if *b != 0 => wide(data, u16::from_be_bytes),
        _ => match std::str::from_utf8(data) {
            Ok(text) => text.to_owned(),
            Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(data).0.into_owned(),
        },
    };
    all.trim_start_matches('\u{feff}').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(title: &str, format: &str) -> Book {
        Book { from: "zotero".into(), id: title.into(), title: title.into(), format: format.into(), ..Book::default() }
    }

    fn found(line: u64, start: i64, certain: bool) -> Value {
        json!({"status": "found", "certain": certain, "scan": format!("s{line}"), "lines": [line],
               "places": [{"section": 1, "start": start, "end": start + 5, "quote": format!("q{start}"), "near": 0.5}]})
    }

    /// Three lines, each a highlight.
    fn work() -> Work {
        let mut w = Work::new(book("Alice", "EPUB"), &json!({}));
        w.add(["one", "two", "three"].map(String::from));
        assert_eq!(w.begin_search().unwrap()["text"], "one\ntwo\nthree");
        assert!(!w.end_search(Ok(json!([found(0, 10, true), found(1, 20, true), found(2, 30, false)]))));
        w
    }

    #[test]
    fn a_line_during_a_search_asks_for_another() {
        let mut w = work();
        w.begin_search().unwrap();
        w.add(["four".into()]);
        assert!(w.begin_search().is_none());
        assert!(w.end_search(Ok(json!([found(0, 10, true)]))));
        assert!(w.begin_search().unwrap()["text"].as_str().unwrap().ends_with("four"));
    }

    #[test]
    fn a_search_keeps_notes_and_what_was_sent() {
        let mut w = work();
        let id = w.hits[0].ids[0];
        w.hit_mut(id).unwrap().note = "mine".into();
        w.hit_mut(id).unwrap().sent = true;
        w.begin_search().unwrap();
        w.end_search(Ok(json!([found(0, 10, true), found(1, 20, true)])));
        assert_eq!((w.hit(id).unwrap().note.as_str(), w.hit(id).unwrap().sent), ("mine", true));
        // Grown by a line, it is another highlight to send, still with its note.
        let mut grown = found(0, 10, true);
        grown["scan"] = "longer".into();
        w.begin_search().unwrap();
        w.end_search(Ok(json!([grown])));
        assert_eq!((w.hit(id).unwrap().note.as_str(), w.hit(id).unwrap().sent), ("mine", false));
    }

    #[test]
    fn removed_and_brought_back() {
        let mut w = work();
        let (id, hit) = (w.hits[1].ids[0], w.hits[1].clone());
        let was = w.remove(id);
        assert_eq!((w.live().count(), w.lines[1].text.as_str()), (2, ""));
        w.restore(hit, was);
        assert_eq!((w.live().count(), w.lines[1].text.as_str()), (3, "two"));
    }

    #[test]
    fn fixed_words_take_the_place_of_the_old() {
        let mut w = work();
        let id = w.hits[1].ids[0];
        w.hit_mut(id).unwrap().note = "mine".into();
        w.type_in("better", Some(id));
        let texts: Vec<&str> = w.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["one", "", "better", "", "", "three"]);
        assert_eq!((w.hit(id).unwrap().status, w.hit(id).unwrap().note.as_str()), (Status::Missing, "mine"));
    }

    #[test]
    fn sent_only_if_no_app_failed() {
        let mut w = work();
        w.begin_sending(vec![(Zotero, "a".into()), (Readwise, String::new())], false);
        assert_eq!(w.send_row(0).unwrap()["items"].as_array().unwrap().len(), 3);
        let results = |r: [&str; 3]| Ok(r.iter().map(|r| json!({"result": r, "quote": "q"})).collect());
        w.row_sent(0, results(["sent", "lost", "sent"]));
        w.row_sent(1, results(["already", "lost", "failed"]));
        assert!(w.send_row(2).is_none());
        w.all_sent();
        assert_eq!(w.hits.iter().map(|h| (h.sent, h.failed)).collect::<Vec<_>>(), [(true, false), (false, true), (false, true)]);
        assert_eq!(w.sending.as_ref().unwrap().rows[0].says, "2 added, 1 not in that copy of the book.");
        // A note written afterwards goes to where the highlight went.
        let id = w.hits[0].ids[0];
        w.hit_mut(id).unwrap().note = "late".into();
        let (hit, note, orders) = w.waiting_note().unwrap();
        assert_eq!((hit, orders.len(), &orders[0].1["items"][0]["was"]), (id, 2, &json!("")));
        w.note_sent(hit, note, true);
        assert!(w.waiting_note().is_none());
    }

    #[test]
    fn only_what_is_certain_goes_by_itself() {
        let mut w = work();
        w.begin_sending(vec![(Zotero, "a".into())], true);
        assert_eq!(w.sending.as_ref().unwrap().count, 2);
    }

    #[test]
    fn the_same_book_elsewhere() {
        let mut w = work();
        let all = [book("Through the Looking-Glass", "EPUB"), book("ALICE", "PDF"), book("Álice", "EPUB")];
        w.book.from = "file".into();
        for service in SERVICES {
            w.aim(service, &all);
        }
        assert_eq!(w.goes_to(BookFusion), Some("Álice"));
        w.to.clear();
        w.aim(BookFusion, &all[..2]);
        w.aim(Readwise, &[]);
        assert_eq!((w.goes_to(BookFusion), w.goes_to(Readwise)), (None, Some("")));
        assert_eq!(Work::new(w.book.clone(), &w.targets()).targets()["readwise"], w.targets()["readwise"]);
    }

    #[test]
    fn files_of_pens() {
        let mut w = work();
        assert_eq!(w.file(b"\xff\xfeh\0i\0\r\0\n\0"), Ok(()));
        assert_eq!(w.file(b"hi\n"), Err("Nothing new in that file."));
        assert_eq!(w.file(b"hi\ncaf\xe9\n"), Ok(()));
        assert_eq!(w.lines.iter().rfind(|l| !l.text.is_empty()).unwrap().text, "café");
        assert_eq!(w.file(b" "), Err("That file is empty."));
        assert_eq!(w.file(b"PK\x01\x02 a\0b"), Err("That isn't a text file."));
    }
}
