//! Turns one pen scan into words, on this device.

use crate::jbig;
use crate::model::Model;
use std::collections::HashMap;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const GOOD_ENOUGH: f64 = 0.55;
/// Sure of the place in the open book too.
const CLEAR: f64 = 1.90;
/// Of the lines the recognition was taught with.
const HEIGHT: usize = 48;

/// How well a text fits the open book, from 0 to 1.
pub type Fits<'a> = &'a dyn Fn(&str) -> f64;

enum Start {
    Waiting,
    Ready(Model),
    Failed,
}
static MODEL: Mutex<Start> = Mutex::new(Start::Waiting);
static STARTED: Condvar = Condvar::new();
/// How the pen was last held, for each hand.
static USUAL: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// Why a scan can't be read, in words for the person.
#[derive(Debug)]
pub struct Unreadable(pub String);

fn unreadable<T>(why: &str) -> Result<T, Unreadable> {
    Err(Unreadable(why.into()))
}

/// Gives the recognition to use, once it is loaded.
pub fn start(model: Result<Model, String>) {
    let started = match model {
        Ok(mut model) => {
            // The first run is slow, so it is not left to the first scan.
            if let Err(e) = model.run(&vec![0.0; HEIGHT * 480], HEIGHT, 480) {
                crate::log::note(&e);
            }
            Start::Ready(model)
        }
        Err(e) => {
            crate::log::note(&e);
            Start::Failed
        }
    };
    *crate::lock(&MODEL) = started;
    STARTED.notify_all();
}

/// Rows of dots, one after the other. 1 is ink.
#[derive(Clone)]
struct Image {
    height: usize,
    width: usize,
    dots: Vec<u8>,
}

impl Image {
    fn from(height: usize, width: usize, dot: impl Fn(usize, usize) -> u8) -> Self {
        let mut dots = Vec::with_capacity(height * width);
        for y in 0..height {
            dots.extend((0..width).map(|x| dot(y, x)));
        }
        Image { height, width, dots }
    }

    fn row(&self, y: usize) -> &[u8] {
        &self.dots[y * self.width..(y + 1) * self.width]
    }

    /// The ink in each row.
    fn ink(&self) -> Vec<u32> {
        (0..self.height).map(|y| self.row(y).iter().map(|&d| d as u32).sum()).collect()
    }
}

/// A line of text ready to be read: 0 is ink, 1 is paper.
struct Line {
    height: usize,
    width: usize,
    dots: Vec<f32>,
}

/// What the pen saw, as it sent it: a row for each moment, 128 dots wide.
fn picture(data: &[u8]) -> Result<Vec<Vec<u8>>, Unreadable> {
    let Some(start) = memchr::memmem::rfind(data, b"\xff\xff\xff\x04\x00") else {
        return unreadable("This pen is an older kind, whose pictures this can't read yet.");
    };
    let end = memchr::memmem::find(&data[start..], b"\xff\xff\xff\x04\x07").map_or(data.len(), |n| start + n);
    let body = data.get(start + 9..end).unwrap_or(&[]); // four more bytes come before the picture
    let Ok(rows) = jbig::unpack(body) else {
        return unreadable("That scan didn't arrive whole. Scan it again.");
    };
    if rows.len() < 100 {
        return unreadable("That scan was too short. Scan it again.");
    }
    Ok(rows)
}

/// The picture the right way round. A left hand goes from the end of the line to its start, so
/// time runs backwards. The pen can also be held either way up, which only the letters can tell.
fn turned(rows: &[Vec<u8>], hand: &str) -> Vec<Image> {
    let (length, across) = (rows.len(), rows[0].len());
    let left = [
        Image::from(across, length, |y, x| rows[length - 1 - x][y]),
        Image::from(across, length, |y, x| rows[length - 1 - x][across - 1 - y]),
    ];
    let right = [
        Image::from(across, length, |y, x| rows[x][y]),
        Image::from(across, length, |y, x| rows[x][across - 1 - y]),
    ];
    match hand {
        "left" => left.into(),
        "right" => right.into(),
        _ => left.into_iter().chain(right).collect(),
    }
}

/// Takes out the drift of the hand up or down, by the slant that makes the lines of text sharpest.
fn level(image: Image) -> Image {
    let (height, width) = (image.height, image.width);
    let (mut best, mut sharpest) = (0, -1.0);
    let shifts = |drift: i32| -> Vec<i64> {
        (0..width).map(|x| (drift as f64 * (x as f64 / width as f64 - 0.5)).round_ties_even() as i64).collect()
    };
    for drift in (-24..25).step_by(4) {
        let shift = shifts(drift);
        let mut ink = vec![0i64; height];
        for y in 0..height {
            for (x, &dot) in image.row(y).iter().enumerate() {
                let to = y as i64 + shift[x];
                if dot != 0 && to >= 0 && to < height as i64 {
                    ink[to as usize] += 1;
                }
            }
        }
        let sharp: f64 = ink.windows(2).map(|w| ((w[1] - w[0]) * (w[1] - w[0])) as f64).sum();
        if sharp > sharpest * 1.02 {
            (best, sharpest) = (drift, sharp);
        }
    }
    if best == 0 {
        return image;
    }
    let shift = shifts(best);
    Image::from(height, width, |y, x| {
        let from = y as i64 - shift[x];
        if from >= 0 && from < height as i64 { image.dots[from as usize * width + x] } else { 0 }
    })
}

#[derive(Default, Clone)]
struct Shape {
    top: usize,
    tall: usize,
    area: usize,
    middle: f64,
}

/// The separate patches of ink: a picture of their numbers from 1, and what each number is like.
/// Number 0 is the paper.
fn shapes(image: &Image) -> (Vec<u32>, Vec<Shape>) {
    // Runs of ink in each row: row, start, end.
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    let mut firsts = Vec::with_capacity(image.height + 1);
    for y in 0..image.height {
        firsts.push(runs.len());
        let row = image.row(y);
        let mut x = 0;
        while x < row.len() {
            if row[x] == 0 {
                x += 1;
                continue;
            }
            let start = x;
            while x < row.len() && row[x] != 0 {
                x += 1;
            }
            runs.push((y, start, x));
        }
    }
    firsts.push(runs.len());
    let mut parent: Vec<usize> = (0..runs.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for y in 1..image.height {
        let (mut i, mut j) = (firsts[y - 1], firsts[y]);
        while i < firsts[y] && j < firsts[y + 1] {
            if runs[i].1 <= runs[j].2 && runs[j].1 <= runs[i].2 {
                // they touch, corners included
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a] = b;
            }
            if runs[i].2 < runs[j].2 {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    let mut parts = vec![0u32; image.dots.len()];
    let mut number = vec![0usize; runs.len()];
    let mut found = vec![Shape::default()];
    let mut weight = vec![0usize];
    for (i, &(y, start, end)) in runs.iter().enumerate() {
        let r = root(&mut parent, i);
        if number[r] == 0 {
            number[r] = found.len();
            found.push(Shape { top: y, ..Default::default() });
            weight.push(0);
        }
        let k = number[r];
        parts[y * image.width + start..y * image.width + end].fill(k as u32);
        found[k].tall = y - found[k].top + 1;
        found[k].area += end - start;
        weight[k] += (end - start) * y;
    }
    for (shape, weight) in found.iter_mut().zip(weight).skip(1) {
        shape.middle = weight as f64 / shape.area as f64;
    }
    (parts, found)
}

/// Only the scanned line, without the parts of the lines above and below that the pen also sees.
fn main_line(image: &Image) -> Image {
    let height = image.height;
    let (parts, found) = shapes(image);
    let only = |keep: &[bool]| Image {
        dots: parts.iter().map(|&k| keep[k as usize] as u8).collect(),
        ..*image
    };
    let big: Vec<bool> = found.iter().map(|s| s.area >= 12).collect();
    let clean = only(&big);
    let sums = clean.ink();
    if sums.iter().all(|&n| n == 0) {
        return clean;
    }
    let at = |y: usize| sums.get(y).copied().unwrap_or(0) as f64;
    let ink: Vec<f64> = (0..height).map(|y| (at(y.wrapping_sub(1)) + at(y) + at(y + 1)) / 3.0).collect();
    let most = ink.iter().copied().fold(0.0, f64::max);
    let mut bands: Vec<(usize, usize)> = Vec::new();
    for y in (0..height).filter(|&y| ink[y] > 0.22 * most) {
        match bands.last_mut() {
            Some(band) if y - band.1 <= 2 => band.1 = y,
            _ => bands.push((y, y)),
        }
    }
    let tall = height as f64;
    let merit = |&(top, bottom): &(usize, usize)| {
        let cut_off = top <= 2 || bottom + 3 >= height;
        let away = ((top + bottom) as f64 / 2.0 - tall / 2.0).abs() / tall;
        let short = ((bottom - top) as f64) < tall * 0.5;
        ink[top..=bottom].iter().sum::<f64>() * (1.0 - away) * (1.0 - away) * if cut_off && short { 0.4 } else { 1.0 }
    };
    let mut best = bands[0];
    for band in &bands[1..] {
        if merit(band) > merit(&best) {
            best = *band;
        }
    }
    let (top, bottom) = (best.0 as f64, best.1 as f64);
    let reach = (bottom - top) * 0.45; // room for tall letters, tails, dots and quotation marks
    let keep: Vec<bool> = found
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let (first, long) = (s.top as f64, s.tall as f64);
            k > 0
                && s.area >= 12
                && top - reach <= s.middle
                && s.middle <= bottom + reach
                && first < bottom
                && first + long > top - reach
                && ((top - 2.0 <= s.middle && s.middle <= bottom + 2.0) || long < (bottom - top) * 0.6)
                && !((s.top == 0 || s.top + s.tall == height) && long < tall * 0.45)
        })
        .collect();
    only(&keep)
}

/// The line on its own, and as it was in case too much was taken away.
fn tidy(image: &Image) -> Result<Vec<Line>, Unreadable> {
    let mut columns = vec![0usize; image.width];
    for y in 0..image.height {
        for (column, &dot) in columns.iter_mut().zip(image.row(y)) {
            *column += dot as usize;
        }
    }
    let inked = |&n: &usize| n as f64 / image.height as f64 > 0.01;
    let (Some(first), Some(last)) = (columns.iter().position(inked), columns.iter().rposition(inked)) else {
        return unreadable("That scan was blank. Press the tip down while you move.");
    };
    let ink: usize = columns[first..=last].iter().sum();
    let light = ink * 2 > image.height * (last + 1 - first); // light words on a dark ground
    let image = Image::from(image.height, last + 1 - first, |y, x| {
        let dot = image.dots[y * image.width + first + x];
        if light { 1 - dot } else { dot }
    });
    let image = level(image);
    let mut out = Vec::new();
    for version in [main_line(&image), image] {
        let sums = version.ink();
        let (Some(top), Some(bottom)) = (sums.iter().position(|&n| n > 0), sums.iter().rposition(|&n| n > 0)) else {
            continue;
        };
        let (top, bottom) = (top.saturating_sub(6), (bottom + 7).min(version.height));
        let (height, width) = (bottom - top + 12, version.width + 40);
        let mut dots = vec![1.0; height * width];
        for y in top..bottom {
            let to = (y - top + 6) * width + 20;
            for (dot, &ink) in dots[to..].iter_mut().zip(version.row(y)) {
                *dot = 1.0 - ink as f32;
            }
        }
        out.push(Line { height, width, dots });
    }
    Ok(out)
}

/// Which parts of `from` steps each of `to` steps covers: the first and the last, and how much of them.
fn shares(from: usize, to: usize) -> Vec<Vec<(usize, f64)>> {
    let step = from as f64 / to as f64;
    (0..to)
        .map(|i| {
            let (start, end) = (i as f64 * step, if i + 1 == to { from as f64 } else { (i + 1) as f64 * step });
            (start as usize..from)
                .take_while(|&n| (n as f64) < end)
                .map(|n| (n, (end.min(n as f64 + 1.0) - start.max(n as f64)) / step))
                .collect()
        })
        .collect()
}

/// The line at the size the recognition wants, each dot the average of what it covers.
fn resized(line: &Line, height: usize, width: usize) -> Vec<f64> {
    let mut low = vec![0.0f64; height * line.width];
    for (y, parts) in shares(line.height, height).iter().enumerate() {
        let to = &mut low[y * line.width..(y + 1) * line.width];
        for &(from, share) in parts {
            for (sum, &dot) in to.iter_mut().zip(&line.dots[from * line.width..]) {
                *sum += dot as f64 * share;
            }
        }
    }
    let columns = shares(line.width, width);
    let mut out = Vec::with_capacity(height * width);
    for row in low.chunks_exact(line.width) {
        out.extend(columns.iter().map(|parts| parts.iter().map(|&(x, share)| row[x] * share).sum::<f64>()));
    }
    out
}

fn recognise(line: &Line, stretch: f64) -> Result<(String, f64), Unreadable> {
    let size = ((HEIGHT * line.width) as f64 * stretch / line.height as f64).ceil().max(8.0) as usize;
    // Short lines are filled up with grey, which is what the recognition is used to.
    let width = size.max(320);
    let mut filled = vec![0.0f32; HEIGHT * width];
    for (to, from) in filled.chunks_exact_mut(width).zip(resized(line, HEIGHT, size).chunks_exact(size)) {
        for (dot, &value) in to.iter_mut().zip(from) {
            *dot = (value * 2.0 - 1.0) as f32;
        }
    }
    let mut model = crate::lock(&MODEL);
    let Start::Ready(model) = &mut *model else { return not_started() };
    let steps = model.run(&filled, HEIGHT, width).map_err(|e| {
        crate::log::note(&e);
        Unreadable("Something went wrong while reading that scan. Scan it again.".into())
    })?;
    let (mut text, mut sure, mut count, mut before) = (String::new(), 0.0f64, 0, 0);
    for (letter, how_sure) in steps {
        // A letter spread over several steps counts once.
        if letter != 0 && letter != before {
            text += model.letters.get(letter).map_or("", String::as_str);
            sure += how_sure as f64;
            count += 1;
        }
        before = letter;
    }
    Ok((text.trim().to_owned(), if count > 0 { sure / count as f64 } else { 0.0 }))
}

fn not_started<T>() -> Result<T, Unreadable> {
    unreadable("The text recognition didn't start. Close the app and open it again.")
}

/// The tidied versions of a picture, made when they are needed.
struct Lazy {
    image: Image,
    made: Option<Vec<Line>>,
}

impl Lazy {
    fn lines(&mut self) -> Result<&[Line], Unreadable> {
        if self.made.is_none() {
            self.made = Some(tidy(&self.image)?);
        }
        match self.made.as_deref() {
            Some(lines) if !lines.is_empty() => Ok(lines),
            _ => unreadable("That scan was blank. Press the tip down while you move."),
        }
    }
}

struct Readings<'a> {
    found: Vec<(String, f64)>,
    fits: Option<Fits<'a>>,
}

impl Readings<'_> {
    /// How good a reading is. Above CLEAR, no other can be better in a way that matters.
    fn read(&mut self, line: &Line, stretch: f64) -> Result<f64, Unreadable> {
        let (text, sure) = recognise(line, stretch)?;
        let fit = match self.fits {
            Some(fits) if text.chars().count() >= 12 => fits(&text),
            _ => 0.0,
        };
        if !text.is_empty() {
            match self.found.iter_mut().find(|r| r.0 == text) {
                Some(reading) => reading.1 = reading.1.max(sure),
                None => self.found.push((text, sure)),
            }
        }
        Ok(if fit == 0.0 { sure } else { 1.0 + fit })
    }

    fn best(self) -> (String, f64) {
        let length = |t: &str| t.chars().count() as f64;
        let longest = self.found.iter().map(|r| length(&r.0)).fold(0.0, f64::max);
        let merit = |(text, sure): &(String, f64)| {
            sure + self.fits.map_or(0.0, |fits| 2.0 * fits(text) * (length(text) / (0.8 * longest)).min(1.0))
        };
        let mut best = 0;
        for i in 1..self.found.len() {
            if merit(&self.found[i]) > merit(&self.found[best]) {
                best = i;
            }
        }
        self.found.into_iter().nth(best).unwrap_or_default()
    }
}

/// The text of a scan and how sure it is.
///
/// hand: left, right or auto. fits settles which reading to take.
pub fn words(data: &[u8], hand: &str, fits: Option<Fits>) -> Result<(String, f64), Unreadable> {
    let mut ways: Vec<Lazy> =
        turned(&picture(data)?, hand).into_iter().map(|image| Lazy { image, made: None }).collect();
    {
        let waiting = STARTED
            .wait_timeout_while(crate::lock(&MODEL), Duration::from_secs(60), |m| matches!(m, Start::Waiting))
            .unwrap_or_else(|e| e.into_inner());
        if !matches!(*waiting.0, Start::Ready(_)) {
            return not_started();
        }
    }
    let mut readings = Readings { found: Vec::new(), fits };

    // The way the pen was held last time comes first, and mostly settles it.
    let usual = crate::lock(&USUAL).as_ref().and_then(|u| u.get(hand).copied());
    let mut order: Vec<usize> = (0..ways.len()).collect();
    order.sort_by_key(|&i| Some(i) != usual);
    let mut first = vec![0.0f64; ways.len()];
    for &i in &order {
        let line = &ways[i].lines()?[0];
        first[i] = readings.read(line, 0.5)?;
        if first[i] > 1.6 {
            for stretch in [0.75, 0.35] {
                if first[i] <= CLEAR {
                    first[i] = first[i].max(readings.read(line, stretch)?);
                }
            }
        }
        if first[i] > CLEAR {
            crate::lock(&USUAL).get_or_insert_default().insert(hand.to_owned(), i);
            return Ok(readings.best());
        }
    }
    for (i, way) in ways.iter_mut().enumerate() {
        let line = &way.lines()?[0];
        first[i] = first[i].max(readings.read(line, 0.3)?).max(readings.read(line, 0.75)?);
    }
    let mut way = order[0];
    for &i in &order {
        if first[i] > first[way] {
            way = i;
        }
    }
    if first[way] <= CLEAR {
        // A slow hand stretches the letters, so a few widths are tried.
        'found: for (line, widths) in ways[way].lines()?.iter().zip([&[0.4, 0.25, 1.0][..], &[0.35, 0.6]]) {
            for &stretch in widths {
                if readings.read(line, stretch)? > CLEAR {
                    break 'found;
                }
            }
        }
    }
    if readings.found.iter().all(|r| r.1 < GOOD_ENOUGH) {
        return unreadable("Couldn't read that scan. Try again, a little slower and along the middle of the line.");
    }
    Ok(readings.best())
}
