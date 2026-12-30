//! Finds scanned text in an EPUB or PDF and works out where to put the highlight.
//!
//! A pen scan has misread letters, lost spaces and broken line-end hyphens. So the book and the
//! scan are both reduced to a stream of bare letters and digits, the scan is lined up with that
//! stream by edit distance, and the result is mapped back to exact places in the book.

use crate::epub::Epub;
use crate::pdf::Pdf;
use crate::text::{fold, fold_text, is_letter, is_space, tidy, tidy_trim};
use crate::{epub, pdf};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// At or above: placed without asking.
const GOOD: f64 = 0.84;
/// At or above: shown for a yes or no.
const POSSIBLE: f64 = 0.66;
const MIN_LETTERS: usize = 8;
/// For sending without a look: so much is right, and no other place comes this close.
const SURE: f64 = 0.9;
const SURE_AHEAD: f64 = 0.25;
const SURE_LETTERS: usize = 20;
const CHUNK_WORDS: usize = 8;

/// A chapter file of an EPUB, or a page of a PDF.
#[derive(Default)]
pub struct Section {
    pub raw: Vec<char>,
    /// A new paragraph starts at these.
    pub breaks: HashSet<usize>,
    /// Not shown on the page. They can lie within each other.
    pub hidden: Vec<(usize, usize)>,
    pub title: String,
    pub size: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub section: usize,
    /// In the section's raw text.
    pub start: usize,
    pub end: usize,
    pub score: f64,
}

/// A place in the stream of letters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub score: f64,
    pub start: usize,
    pub end: usize,
}

pub enum Kind {
    Epub(Epub),
    Pdf(Pdf),
    /// The text of a Readwise Reader document.
    Html,
}

pub struct Book {
    pub title: String,
    pub author: String,
    pub kind: Kind,
    pub sections: Vec<Section>,
    letters: Vec<char>,
    /// The low byte of each letter, which is faster to search.
    bytes: Vec<u8>,
    /// Where in all the raw text each letter is.
    places: Vec<u32>,
    /// Each section's first position in the stream, and in all the raw text.
    first: Vec<usize>,
    raw_first: Vec<usize>,
    /// The same lines are looked for again as more arrive.
    searched: Mutex<HashMap<String, Arc<Vec<Place>>>>,
}

impl Book {
    /// Reads an EPUB or PDF, or says why it can't be.
    pub fn open(data: Vec<u8>) -> Result<Book, String> {
        let is_pdf = memchr::memmem::find(&data[..data.len().min(1024)], b"%PDF-").is_some();
        if is_pdf {
            let (pdf, title, author, sections) = pdf::read(data)?;
            let book = Book::new(Kind::Pdf(pdf), title, author, sections);
            if book.letters.len() < 200 {
                return Err("This PDF is only page images. Run text recognition (OCR) on it first.".into());
            }
            return Ok(book);
        }
        if data.starts_with(b"PK") {
            let (epub, title, author, sections) = epub::read(data)?;
            let book = Book::new(Kind::Epub(epub), title, author, sections);
            if book.letters.len() < 200 {
                return Err("This EPUB has no readable text. It may be copy-protected or made of page images.".into());
            }
            return Ok(book);
        }
        Err("This isn't an EPUB or PDF file.".into())
    }

    pub fn from_html(source: &str) -> Book {
        let tree = crate::tree::parse_html(if source.is_empty() { "<p></p>" } else { source });
        Book::new(Kind::Html, String::new(), String::new(), vec![epub::read_section(&tree).section])
    }

    fn new(kind: Kind, title: String, author: String, sections: Vec<Section>) -> Book {
        let (mut letters, mut places) = (Vec::new(), Vec::new());
        let (mut first, mut raw_first, mut total) = (Vec::new(), Vec::new(), 0);
        for s in &sections {
            first.push(letters.len());
            raw_first.push(total);
            let mut hidden = s.hidden.clone();
            hidden.sort();
            let mut hidden = hidden.into_iter().peekable();
            for (i, &c) in s.raw.iter().enumerate() {
                while hidden.next_if(|h| i >= h.1).is_some() {}
                if hidden.peek().is_some_and(|h| i >= h.0) {
                    continue;
                }
                fold(c, |f| {
                    letters.push(f);
                    places.push((total + i) as u32);
                });
            }
            total += s.raw.len();
        }
        let bytes = letters.iter().map(|&c| c as u32 as u8).collect();
        Book { title, author, kind, sections, letters, bytes, places, first, raw_first, searched: Mutex::default() }
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            Kind::Epub(_) => "epub",
            Kind::Pdf(_) => "pdf",
            Kind::Html => "html",
        }
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    // ---- places ----

    fn section_of(&self, position: usize) -> usize {
        self.first.partition_point(|&f| f <= position).saturating_sub(1)
    }

    fn last(&self, section: usize) -> usize {
        self.first.get(section + 1).copied().unwrap_or(self.letters.len())
    }

    /// A stretch of the stream as a place in the book, on whole words.
    fn span(&self, place: Place) -> Span {
        let Place { score, mut start, mut end } = place;
        let (mut a, b) = (self.section_of(start), self.section_of(end - 1));
        if a != b {
            // Runs over a chapter or page end: keep the longer part.
            let part = |s: usize| end.min(self.last(s)) as i64 - start.max(self.first[s]) as i64;
            let longest = (a..=b).fold(a, |top, s| if part(s) > part(top) { s } else { top });
            (start, end) = (start.max(self.first[longest]), end.min(self.last(longest)));
            a = longest;
        }
        let (section, base) = (&self.sections[a], self.raw_first[a]);
        let (raw, breaks) = (&section.raw, &section.breaks);
        let (mut lo, mut hi) = (self.places[start] as usize - base, self.places[end - 1] as usize - base + 1);
        while lo > 0 && is_letter(raw[lo - 1]) && !breaks.contains(&lo) {
            lo -= 1;
        }
        while hi < raw.len() && is_letter(raw[hi]) && !breaks.contains(&hi) {
            hi += 1;
        }
        while hi < raw.len() && ".,;:!?…”’\"')]»".contains(raw[hi]) && !breaks.contains(&hi) {
            hi += 1;
        }
        while lo > 0 && "“‘\"([«".contains(raw[lo - 1]) && !breaks.contains(&lo) {
            lo -= 1;
        }
        Span { section: a, start: lo, end: hi, score: crate::round(score, 3) }
    }

    /// How far into the book a place is, from 0 to 1.
    pub fn fraction(&self, section: usize, start: usize) -> f64 {
        let whole = self.raw_first.last().unwrap_or(&0) + self.sections.last().map_or(0, |s| s.raw.len());
        (self.raw_first[section] + start) as f64 / whole.max(1) as f64
    }

    /// The book's own words for a place.
    pub fn quote(&self, span: &Span) -> String {
        let s = &self.sections[span.section];
        let mut out: Vec<char> = Vec::with_capacity(span.end - span.start);
        for i in span.start..span.end {
            if i > span.start && s.breaks.contains(&i) {
                out.push('\n');
            }
            if s.raw[i] != '\u{ad}' && !s.hidden.iter().any(|h| (h.0..h.1).contains(&i)) {
                out.push(s.raw[i]);
            }
        }
        if matches!(self.kind, Kind::Pdf(_)) {
            out = without_line_hyphens(&out);
        }
        tidy_trim(out)
    }

    fn around(&self, span: &Span) -> (String, String) {
        const SIZE: usize = 70;
        let raw = &self.sections[span.section].raw;
        (
            tidy(raw[span.start.saturating_sub(SIZE)..span.start].iter().copied()),
            tidy(raw[span.end..(span.end + SIZE).min(raw.len())].iter().copied()),
        )
    }

    fn label(&self, span: &Span) -> String {
        match self.sections[span.section].title.as_str() {
            "" => format!("Section {}", span.section + 1),
            title => title.into(),
        }
    }

    /// The highlight as Zotero keeps it.
    pub fn zotero(&self, span: &Span) -> Result<Map<String, Value>, String> {
        match &self.kind {
            Kind::Epub(epub) => Ok(epub.zotero(&self.sections, span)),
            Kind::Pdf(pdf) => pdf.zotero(&self.sections[span.section], span),
            Kind::Html => Err("That passage has no place on the page.".into()),
        }
    }

    pub fn bookfusion(&self, span: &Span) -> Map<String, Value> {
        epub::bookfusion(&self.sections, span)
    }

    // ---- finding ----

    /// Each place where the letters are exactly these, overlaps included.
    fn exact<'a>(&'a self, what: &'a [char]) -> impl Iterator<Item = usize> + 'a {
        let bytes: Vec<u8> = what.iter().map(|&c| c as u32 as u8).collect();
        let finder = memchr::memmem::Finder::new(&bytes).into_owned();
        let mut from = 0;
        std::iter::from_fn(move || loop {
            let at = from + finder.find(self.bytes.get(from..)?)?;
            from = at + 1;
            if self.letters[at..at + what.len()] == *what {
                return Some(at);
            }
        })
    }

    /// Whether a scan can only be this stretch of the stream, even if the pen misread some letters of it.
    /// The highlight takes the book's words, so what counts is the place, and where it begins and ends.
    fn certain(&self, scan: &str, start: usize, end: usize) -> bool {
        let q: Vec<char> = fold_text(scan).chars().collect();
        let here = &self.letters[start..end];
        if q.len() < SURE_LETTERS {
            return false;
        }
        if q == here {
            return self.exact(&q).take(2).count() == 1;
        }
        if !here.starts_with(&q[..3]) || !here.ends_with(&q[q.len() - 3..]) {
            return false;
        }
        // The beginning of a long scan tells as much as all of it.
        let part = &q[..q.len().min(400)];
        let text = &here[..here.len().min(part.len() + part.len() / 8)];
        let score = 1.0 - align(part, text).0 as f64 / part.len() as f64;
        let whole = q.len().abs_diff(here.len()) * 10 <= q.len();
        let rival = self.candidates(&part.iter().collect::<String>());
        let rival = rival.iter().filter(|c| c.start >= end || c.end <= start).map(|c| c.score).fold(0.0, f64::max);
        whole && score >= SURE && rival <= score - SURE_AHEAD
    }

    /// Likely starts, by how many short runs of letters line up.
    fn seeds(&self, q: &[char], k: usize) -> Vec<i64> {
        let mut votes: Vec<(i64, i64)> = Vec::new(); // in the order they came up
        let mut at: HashMap<i64, usize> = HashMap::new();
        let step = ((q.len() - k) / 120).max(1);
        for i in (0..=q.len() - k).step_by(step) {
            for hit in self.exact(&q[i..i + k]).take(150) {
                let block = (hit as i64 - i as i64) >> 4;
                let n = *at.entry(block).or_insert_with(|| {
                    votes.push((block, 0));
                    votes.len() - 1
                });
                votes[n].1 += 1;
            }
        }
        let mut scored: Vec<(i64, i64)> =
            votes.iter().map(|&(b, n)| (b, n + at.get(&(b + 1)).map_or(0, |&next| votes[next].1))).collect();
        scored.sort_by_key(|&(_, n)| -n);
        scored.truncate(12);
        scored.into_iter().map(|(b, _)| b << 4).collect()
    }

    /// Best places for a scan, best first.
    pub fn candidates(&self, text: &str) -> Arc<Vec<Place>> {
        let q = fold_text(text);
        if let Some(found) = crate::lock(&self.searched).get(&q) {
            return found.clone();
        }
        let found = Arc::new(self.search(&q.chars().collect::<Vec<_>>()));
        let mut searched = crate::lock(&self.searched);
        if searched.len() > 2000 {
            searched.clear();
        }
        searched.insert(q, found.clone());
        found
    }

    fn search(&self, q: &[char]) -> Vec<Place> {
        if q.len() < 4 {
            return Vec::new();
        }
        let mut found: Vec<Place> = Vec::new();
        let slack = 24 + q.len() / 8;
        for k in [7, 5, 4] {
            if q.len() < k {
                continue;
            }
            for at in self.seeds(q, k) {
                let lo = (at - slack as i64).max(0) as usize;
                let hi = ((at + (32 + q.len() + slack) as i64).max(0) as usize).min(self.letters.len());
                let (edits, a, b) = align(q, &self.letters[lo..hi]);
                if b > a {
                    found.push(Place { score: 1.0 - edits as f64 / q.len() as f64, start: lo + a, end: lo + b });
                }
            }
            if found.iter().any(|c| c.score >= GOOD) {
                break;
            }
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut best: Vec<Place> = Vec::new();
        for c in found {
            if best.iter().all(|o| c.start >= o.end || c.end <= o.start) {
                best.push(c);
            }
        }
        best
    }

    /// The place of a clean quote, from another copy of the same book.
    pub fn locate(&self, quote: &str, near: Option<f64>) -> Option<Span> {
        let q: Vec<char> = fold_text(quote).chars().collect();
        if q.is_empty() {
            return None;
        }
        let mut hits: Vec<Place> =
            self.exact(&q).take(500).map(|at| Place { score: 1.0, start: at, end: at + q.len() }).collect();
        if hits.is_empty() {
            let found = self.candidates(quote);
            let least = found.first()?.score - 0.04;
            hits = found.iter().copied().filter(|c| c.score >= GOOD && c.score >= least).collect();
        }
        let mut spans = hits.into_iter().map(|h| self.span(h));
        let first = spans.next()?;
        let Some(near) = near else { return Some(first) };
        let away = |s: &Span| (self.fraction(s.section, s.start) - near).abs();
        Some(spans.fold(first, |best, s| if away(&s) < away(&best) { s } else { best }))
    }
}

/// Joins words that a line end cut in two.
fn without_line_hyphens(text: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == '-' && i > 0 && (is_letter(text[i - 1]) || text[i - 1] == '_') {
            let after = i + 1 + (text.get(i + 1) == Some(&'\r')) as usize;
            if text.get(after) == Some(&'\n') && text.get(after + 1).is_some_and(char::is_ascii_lowercase) {
                i = after + 1;
                continue;
            }
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

/// Fewest edits that turn q into some stretch of text: (edits, start, end).
fn align(q: &[char], text: &[char]) -> (u32, usize, usize) {
    // For each end in the text: the edits so far, and where the stretch began.
    let mut row: Vec<(u32, u32)> = (0..=text.len() as u32).map(|j| (0, j)).collect();
    for (i, &qc) in q.iter().enumerate() {
        let mut corner = row[0];
        let mut left = (i as u32 + 1, 0);
        row[0] = left;
        for (&tc, here) in text.iter().zip(&mut row[1..]) {
            let above = *here;
            let mut best = (corner.0 + (qc != tc) as u32, corner.1);
            if above.0 + 1 < best.0 || (above.0 + 1 == best.0 && above.1 > best.1) {
                best = (above.0 + 1, above.1);
            }
            if left.0 + 1 < best.0 {
                best = (left.0 + 1, left.1);
            }
            corner = above;
            left = best;
            *here = best;
        }
    }
    let mut end = 0;
    for (j, here) in row.iter().enumerate() {
        if here.0 < row[end].0 {
            end = j;
        }
    }
    (row[end].0, row[end].1 as usize, end)
}

// ---- scans to highlights ----

struct Piece {
    text: String,
    /// Scans between two blank lines.
    group: usize,
    /// Best first.
    options: Vec<Place>,
    unsure: bool,
    /// Which lines of the text it came from.
    lines: BTreeSet<usize>,
}

struct Found {
    group: usize,
    scan: String,
    start: usize,
    end: usize,
    unsure: bool,
    options: Vec<Place>,
    lines: BTreeSet<usize>,
    /// The score of the whole, for a part of a passage that was split.
    given: Option<f64>,
}

enum Row {
    Found(Found),
    Missing { scan: String, group: usize, lines: BTreeSet<usize> },
}

/// Every scan in the text, joined where the pen went line by line.
pub fn match_scans(book: &Book, text: &str) -> Vec<Value> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut group = 0;
    for (number, line) in text.replace('\r', "").split('\n').enumerate() {
        let words: Vec<&str> = line.split(is_space).filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            group += 1;
            continue;
        }
        // The pen can run separate passages together on one line, so a long line is placed a few
        // words at a time and joined again below.
        let mut parts: Vec<&[&str]> = vec![&words];
        if words.len() > CHUNK_WORDS * 2 {
            parts = words.chunks(CHUNK_WORDS).collect();
            if parts[parts.len() - 1].len() < 4 {
                parts.truncate(parts.len() - 2);
                parts.push(&words[parts.len() * CHUNK_WORDS..]);
            }
        }
        for part in parts {
            let chunk = part.join(" ");
            let found = book.candidates(&chunk);
            let least = found.first().map_or(1.0, |c| c.score - 0.06).max(POSSIBLE);
            let options = found.iter().copied().filter(|c| c.score >= least).take(20).collect();
            pieces.push(Piece { text: chunk, group, options, unsure: false, lines: BTreeSet::from([number]) });
        }
        if let Some(last) = pieces.last_mut() {
            last.text.push('\n');
        }
    }
    settle_repeats(&mut pieces);
    join(book, pieces)
}

/// Where a scan fits several places, take the one beside its neighbours.
fn settle_repeats(pieces: &mut [Piece]) {
    for i in 0..pieces.len() {
        if pieces[i].options.len() < 2 {
            pieces[i].unsure = fold_text(&pieces[i].text).chars().count() < MIN_LETTERS;
            continue;
        }
        let near: Vec<usize> = [i.wrapping_sub(1), i + 1]
            .into_iter()
            .filter_map(|j| pieces.get(j))
            .filter(|p| p.options.len() == 1 && p.options[0].score >= GOOD)
            .map(|p| p.options[0].start)
            .collect();
        let mut gaps: Vec<(usize, usize)> = pieces[i]
            .options
            .iter()
            .enumerate()
            .map(|(k, o)| (near.iter().map(|n| o.start.abs_diff(*n)).min().unwrap_or(1_000_000_000), k))
            .collect();
        gaps.sort();
        let piece = &mut pieces[i];
        if gaps[0].0 < 1500 && gaps[1].0 > 2 * gaps[0].0 + 200 {
            piece.options = vec![piece.options[gaps[0].1]];
        } else {
            piece.unsure = true;
        }
    }
}

fn join(book: &Book, pieces: Vec<Piece>) -> Vec<Value> {
    let mut out: Vec<Row> = Vec::new();
    let mut current: Option<Found> = None;
    let mut lost: Vec<Piece> = Vec::new(); // not placed, since the last placed one

    fn give_up(out: &mut Vec<Row>, lost: &mut Vec<Piece>) {
        for p in lost.drain(..) {
            match out.last_mut() {
                Some(Row::Missing { scan, group, lines }) if *group == p.group => {
                    *scan += " ";
                    *scan += &p.text;
                    lines.extend(p.lines);
                }
                _ => out.push(Row::Missing { scan: p.text, group: p.group, lines: p.lines }),
            }
        }
    }

    for mut p in pieces {
        let Some(&place) = p.options.first() else {
            if current.as_ref().is_some_and(|c| c.group != p.group) {
                out.extend(current.take().map(Row::Found));
            }
            lost.push(p);
            continue;
        };
        if let Some(now) = current.as_mut().filter(|c| !p.unsure && !c.unsure && p.group == c.group) {
            let gap = place.start as i64 - now.end as i64;
            let missed: usize = lost.iter().map(|l| fold_text(&l.text).chars().count()).sum();
            let room = 12 + (missed as f64 * 1.6) as i64;
            let same = book.section_of(place.start) == book.section_of(now.start);
            if same
                && -((place.end - place.start) as i64) <= gap
                && gap <= room
                && gap as f64 >= missed as f64 * 0.4 - 12.0
            {
                for l in lost.drain(..) {
                    now.scan += " ";
                    now.scan += &l.text;
                    now.lines.extend(l.lines);
                }
                now.scan += " ";
                now.scan += &p.text;
                now.lines.extend(p.lines);
                now.end = now.end.max(place.end);
                now.start = now.start.min(place.start);
                continue;
            }
            if lost.len() == 1 {
                spread(book, now, &mut lost, &mut p);
            }
        }
        out.extend(current.take().map(Row::Found));
        give_up(&mut out, &mut lost);
        current = Some(Found {
            group: p.group,
            scan: p.text,
            start: p.options[0].start,
            end: p.options[0].end,
            unsure: p.unsure,
            options: p.options,
            lines: p.lines,
            given: None,
        });
    }
    out.extend(current.take().map(Row::Found));
    give_up(&mut out, &mut lost);
    // A line of which another part went elsewhere, or nowhere, has more to it than its highlight shows.
    let mut seen: HashMap<usize, usize> = HashMap::new();
    for Row::Found(Found { lines, .. }) | Row::Missing { lines, .. } in &out {
        lines.iter().for_each(|&l| *seen.entry(l).or_default() += 1);
    }
    out.into_iter()
        .flat_map(|row| match row {
            Row::Missing { scan, lines, .. } => {
                vec![json!({"status": "missing", "scan": tidy_trim(scan.chars()), "lines": lines, "places": []})]
            }
            Row::Found(found) => {
                let whole = found.lines.iter().all(|l| seen[l] == 1);
                split(book, &found).into_iter().map(|part| describe(book, &found, part, whole)).collect()
            }
        })
        .collect()
}

/// A passage that runs on to the next page or chapter becomes one highlight on each.
/// The parts, with the score of the whole if there are several.
fn split(book: &Book, r: &Found) -> Vec<(usize, usize, Option<f64>)> {
    if !r.unsure {
        let (a, b) = (book.section_of(r.start), book.section_of(r.end - 1));
        let mut ends = vec![r.start];
        ends.extend((a + 1..=b).map(|s| book.first[s]));
        ends.push(r.end);
        let score = r.options.iter().map(|o| o.score).fold(0.0, f64::max);
        let parts: Vec<_> =
            ends.windows(2).filter(|w| w[1] >= w[0] + 4).map(|w| (w[0], w[1], Some(score))).collect();
        if parts.len() > 1 {
            return parts;
        }
    }
    vec![(r.start, r.end, r.given)]
}

/// A chunk that straddles two passages: give each its share of the words.
fn spread(book: &Book, before: &mut Found, lost: &mut Vec<Piece>, after: &mut Piece) {
    let words: Vec<&str> = lost[0].text.split(is_space).filter(|w| !w.is_empty()).collect();
    let mut best: Option<(u32, usize, usize, usize)> = None;
    let letters = |from: usize, to: usize| &book.letters[from.min(book.letters.len())..to.min(book.letters.len())];
    for cut in 0..=words.len() {
        let left: Vec<char> = fold_text(&words[..cut].join(" ")).chars().collect();
        let right: Vec<char> = fold_text(&words[cut..].join(" ")).chars().rev().collect();
        let (mut cost, mut grow, mut back) = (0, 0, 0);
        if !left.is_empty() {
            (cost, grow) = prefix(&left, letters(before.end, before.end + left.len() + 6));
        }
        if !right.is_empty() {
            let start = after.options[0].start;
            let text: Vec<char> = letters(start.saturating_sub(right.len() + 6), start).iter().rev().copied().collect();
            let (c, b) = prefix(&right, &text);
            cost += c;
            back = b;
        }
        if best.is_none_or(|b| cost < b.0) {
            best = Some((cost, cut, grow, back));
        }
    }
    let Some((cost, cut, grow, back)) = best else { return };
    if cost as f64 > 0.34 * fold_text(&lost[0].text).chars().count() as f64 {
        return;
    }
    before.end += grow;
    before.scan += " ";
    before.scan += &words[..cut].join(" ");
    if cut > 0 {
        before.lines.extend(&lost[0].lines);
    }
    if cut < words.len() {
        after.lines.extend(&lost[0].lines);
    }
    after.options[0].start -= back;
    let mut text = words[cut..].to_vec();
    text.push(&after.text);
    after.text = text.join(" ");
    lost.clear();
}

/// Edits to turn q into the beginning of text, and how much of it.
fn prefix(q: &[char], text: &[char]) -> (u32, usize) {
    let mut row: Vec<u32> = (0..=text.len() as u32).collect();
    for (i, &qc) in q.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i as u32 + 1;
        for (j, &tc) in text.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (corner + (qc != tc) as u32).min(above + 1).min(row[j] + 1);
            corner = above;
        }
    }
    let end = (0..row.len()).fold(0, |end, j| if row[j] < row[end] { j } else { end });
    (row[end], end)
}

fn describe(book: &Book, r: &Found, (start, end, given): (usize, usize, Option<f64>), whole: bool) -> Value {
    let scan = tidy_trim(r.scan.chars());
    let spans: Vec<Span> = if r.unsure {
        r.options.iter().map(|&o| book.span(o)).collect()
    } else {
        let q: Vec<char> = fold_text(&scan).chars().collect();
        let score = given.unwrap_or_else(|| {
            if q.len() < 900 {
                let text = &book.letters[start.saturating_sub(12)..(end + 12).min(book.letters.len())];
                1.0 - align(&q, text).0 as f64 / q.len() as f64
            } else {
                r.options.iter().map(|o| o.score).fold(0.0, f64::max)
            }
        });
        vec![book.span(Place { score, start, end })]
    };
    // Certain is what can be sent without a look.
    let certain = whole && !r.unsure && spans[0].score >= SURE && book.certain(&scan, r.start, r.end);
    let status = if r.unsure || spans[0].score < GOOD { "review" } else { "found" };
    let places: Vec<Value> = spans
        .iter()
        .map(|s| {
            let (before, after) = book.around(s);
            json!({"section": s.section, "start": s.start, "end": s.end, "score": s.score, "quote": book.quote(s),
                   "before": before, "after": after, "label": book.label(s), "near": book.fraction(s.section, s.start)})
        })
        .collect();
    json!({"status": status, "certain": certain, "scan": scan, "lines": r.lines, "places": places})
}
