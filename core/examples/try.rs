//! For trying the parts by hand, and for comparing two versions of them.
//!
//!     try read LIBRARY MODEL HAND [--book FILE] SCAN...      what the scans say, and how long it took
//!     try find PDFIUM BOOK < texts.json                      where a list of texts is in a book

use highlighter::{matcher, model, reader};
use serde_json::{json, Value};
use std::{path::Path, time::Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["read", library, model, hand, ref scans @ ..] => {
            let begun = Instant::now();
            reader::start(model::Model::new(Path::new(library), &std::fs::read(model).unwrap(), 0));
            eprintln!("ready after {:?}", begun.elapsed());
            let (book, scans) = match scans {
                ["--book", file, rest @ ..] => (Some(matcher::Book::open(std::fs::read(file).unwrap()).unwrap()), rest),
                rest => (None, rest),
            };
            let fits = |text: &str| book.as_ref().and_then(|b| b.candidates(text).first().map(|c| c.score)).unwrap_or(0.0);
            for scan in scans {
                let data = std::fs::read(scan).unwrap();
                let begun = Instant::now();
                let read = reader::words(&data, hand, book.as_ref().map(|_| &fits as reader::Fits));
                let took = begun.elapsed().as_secs_f64();
                println!("{}", match read {
                    Ok((text, sure)) => json!({"scan": scan, "text": text, "sure": sure, "took": took}),
                    Err(e) => json!({"scan": scan, "why": e.0, "took": took}),
                });
            }
        }
        ["find", pdfium, file] => {
            highlighter::use_pdf_library(Path::new(pdfium));
            let texts: Vec<String> = serde_json::from_reader(std::io::stdin()).unwrap();
            let begun = Instant::now();
            let book = match matcher::Book::open(std::fs::read(file).unwrap()) {
                Ok(book) => book,
                Err(why) => return println!("{}", json!({ "why": why })),
            };
            let opened = begun.elapsed().as_secs_f64();
            let sections: Vec<Value> = book.sections.iter().map(|s| {
                let mut breaks: Vec<_> = s.breaks.iter().collect();
                breaks.sort();
                json!([s.raw.iter().collect::<String>(), breaks, s.hidden, s.title, s.size])
            }).collect();
            let begun = Instant::now();
            let found: Vec<Value> = texts.iter().map(|text| {
                let rows = matcher::match_scans(&book, text);
                let places: Vec<Value> = rows.iter().flat_map(|r| r["places"].as_array().unwrap()).map(|p| {
                    let span = book.locate(p["quote"].as_str().unwrap(), p["near"].as_f64());
                    span.map_or(Value::Null, |s| json!([s.section, s.start, s.end, book.zotero(&s).ok(), book.bookfusion(&s)]))
                }).collect();
                json!([rows, places])
            }).collect();
            let took = begun.elapsed().as_secs_f64();
            println!("{}", json!({"title": book.title, "author": book.author, "sections": sections, "found": found,
                                  "opened": opened, "took": took}));
        }
        _ => eprintln!("see the top of examples/try.rs"),
    }
}
