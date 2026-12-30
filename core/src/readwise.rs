//! Readwise: its list of highlights, and books in Readwise Reader.

use crate::app::{problem, Device, Item, Problem, Rows, Sent};
use crate::matcher::{Book, Kind};
use crate::net::{quoted, reach, string, Answer};
use serde_json::{json, Value};
use std::sync::Arc;

/// The app's first name, kept so that Readwise adds to the same books.
const SOURCE: &str = "scan_to_ebook";

pub struct Readwise {
    pub device: Arc<dyn Device>,
    pub address: String,
}

/// The first so many characters.
fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

impl Readwise {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Answer, Problem> {
        let token = self.device.secret("readwise").ok_or_else(|| problem("Readwise isn't connected yet."))?;
        let sign_in = format!("Token {token}");
        let mut tries = 0;
        let answer = loop {
            let url = format!("{}{path}", self.address);
            let answer = reach("Readwise", method, &url, &[("Authorization", &sign_in)], body, 30)?;
            tries += 1;
            if tries == 3 || answer.status != 429 {
                break answer;
            }
            answer.wait(20, 60);
        };
        if matches!(answer.status, 401 | 403) {
            return Err(problem("Readwise didn't accept the access token. Connect Readwise again."));
        }
        Ok(answer)
    }

    pub fn connect(&self, token: &str) -> Result<(), Problem> {
        let url = format!("{}/api/v2/auth/", self.address);
        let wrong = "Readwise didn't accept that access token. Copy it again from readwise.io/access_token.";
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(problem(wrong));
        }
        let answer = reach("Readwise", "GET", &url, &[("Authorization", &format!("Token {token}"))], None, 30)?;
        if answer.status != 204 {
            return Err(problem(wrong));
        }
        self.device.keep("readwise", Some(token));
        Ok(())
    }

    pub fn books(&self) -> Result<Vec<Value>, Problem> {
        let mut out = Vec::new();
        for kind in ["epub", "pdf"] {
            let mut cursor = String::new();
            loop {
                let more = if cursor.is_empty() { String::new() } else { format!("&pageCursor={}", quoted(&cursor)) };
                let answer = self.call("GET", &format!("/api/v3/list/?category={kind}{more}"), None)?;
                if answer.status != 200 {
                    return Err(problem(format!("Readwise answered {}: {}", answer.status, answer.said())));
                }
                let got = answer.json()?;
                for d in got["results"].as_array().into_iter().flatten() {
                    let title = d["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("Untitled");
                    out.push(json!({"id": d["id"], "title": title, "author": string(&d["author"]),
                                    "format": kind.to_uppercase()}));
                }
                cursor = string(&got["nextPageCursor"]);
                if cursor.is_empty() {
                    break;
                }
            }
        }
        out.sort_by_cached_key(|b| string(&b["title"]).to_lowercase());
        Ok(out)
    }

    fn renote(&self, path: &str, body: Value) -> Result<&'static str, Problem> {
        let answer = self.call("PATCH", path, Some(&body))?;
        if answer.status == 200 {
            return Ok("noted");
        }
        crate::log::note(&format!("Readwise refused a note: {} {}", answer.status, answer.said()));
        Ok("failed")
    }

    /// The address of a highlight in the list: the one of these numbers that has these words.
    fn listed(&self, ids: &Value, quote: &str) -> Result<Option<String>, Problem> {
        let words = crate::text::fold_text(&cut(quote, 8191));
        for id in ids.as_array().into_iter().flatten().filter_map(Value::as_u64) {
            let path = format!("/api/v2/highlights/{id}/");
            let answer = self.call("GET", &path, None)?;
            if answer.status == 200 && crate::text::fold_text(&string(&answer.json()?["text"])) == words {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// Highlights on the page of a book in Readwise Reader. They reach Readwise from there.
    pub fn in_reader(&self, book_id: &str, items: &[Item], sent: &Sent) -> Result<Rows, Problem> {
        let answer = self.call("GET", &format!("/api/v3/list/?id={}&withHtmlContent=true", quoted(book_id)), None)?;
        let found = if answer.status == 200 { answer.json()? } else { Value::Null };
        let Some(document) = found["results"].get(0) else {
            return Err(problem("Readwise couldn't open that book."));
        };
        let book = Book::from_html(document["html_content"].as_str().unwrap_or(""));
        if book.is_empty() {
            return Err(problem(
                "Readwise has no text for that book, so highlights can't be placed in it. Choose “Highlights list only” \
                 instead.",
            ));
        }
        let mut rows = Rows::new();
        for item in items {
            let quote = item.quote.clone();
            let Some(span) = book.locate(&quote, Some(item.near)) else {
                rows.push(("lost", quote));
                continue;
            };
            let key = Sent::key("reader", book_id, &format!("{}-{}", span.start, span.end));
            if sent.has(&key) {
                let result = match (&item.was, sent.id(&key).as_str()) {
                    (None, _) => "already",
                    (_, None) => "failed",
                    (_, Some(id)) => self.renote(&format!("/api/v3/update/{}/", quoted(id)), json!({"notes": item.note}))?,
                };
                rows.push((result, quote));
                continue;
            }
            let exact: String = book.sections[span.section].raw[span.start..span.end].iter().collect();
            let mut contents = vec![exact, book.quote(&span)];
            contents.dedup();
            let mut status = 0;
            for content in contents {
                let mut body = json!({"parent_id": book_id, "content": content});
                if !item.note.is_empty() {
                    body["notes"] = item.note.clone().into();
                }
                let answer = self.call("POST", "/api/v3/save/", Some(&body))?;
                status = answer.status;
                if matches!(status, 200 | 201) {
                    sent.add(&key, answer.json().map_or(Value::Null, |a| a["id"].clone()), &quote);
                    break;
                }
            }
            let result = match status {
                200 | 201 => "sent",
                400 => "lost",
                _ => "failed",
            };
            rows.push((result, quote));
        }
        Ok(rows)
    }

    /// Highlights in the Readwise list, in the book's order, with the page for a PDF.
    pub fn in_list(&self, title: &str, author: &str, book: &Book, items: &[Item], sent: &Sent) -> Result<Rows, Problem> {
        let (mut rows, mut new, mut keys) = (Rows::new(), Vec::new(), Vec::new());
        for Item { quote, near, note, was } in items {
            let place = format!("{}{:?}", crate::text::fold_text(quote), crate::round(*near, 3));
            let key = Sent::key("readwise", title, &place);
            if sent.has(&key) {
                let result = match was {
                    None => "already",
                    Some(_) => match self.listed(&sent.id(&key), quote)? {
                        Some(path) => self.renote(&path, json!({"note": note}))?,
                        None => "failed",
                    },
                };
                rows.push((result, quote.clone()));
                continue;
            }
            let mut row = json!({"text": cut(quote, 8191), "title": cut(title, 511), "category": "books",
                                 "source_type": SOURCE});
            if !author.is_empty() {
                row["author"] = cut(author, 1024).into();
            }
            if !note.is_empty() {
                row["note"] = note.clone().into();
            }
            let page = match book.kind {
                Kind::Pdf(_) => book.locate(quote, Some(*near)).map(|span| span.section + 1),
                _ => None,
            };
            (row["location"], row["location_type"]) = match page {
                Some(page) => (page.into(), "page".into()),
                None => (((near * 1_000_000.0) as i64).into(), "order".into()),
            };
            rows.push(("sent", quote.clone()));
            new.push(row);
            keys.push(key);
        }
        if !new.is_empty() {
            let answer = self.call("POST", "/api/v2/highlights/", Some(&json!({"highlights": new})))?;
            if answer.status != 200 {
                return Err(problem(format!("Readwise refused the highlights ({}: {})", answer.status, answer.said())));
            }
            // Readwise doesn't say which number is which highlight's, so each keeps them all.
            let ids: Value = answer.json().map_or(Value::Null, |a| {
                let books = a.as_array().into_iter().flatten();
                books.flat_map(|b| b["modified_highlights"].as_array().into_iter().flatten()).cloned().collect()
            });
            for (key, row) in keys.iter().zip(&new) {
                sent.add(key, ids.clone(), &string(&row["text"]));
            }
        }
        Ok(rows)
    }
}
