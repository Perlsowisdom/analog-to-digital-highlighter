//! Analog to Digital Highlighter: turns what a Scanmarker pen scans into highlights in ebooks.
//!
//! This is the part that a computer and a phone share. What differs between devices comes in
//! through app::Device.

pub mod app;
mod bookfusion;
mod calibre;
mod epub;
mod jbig;
pub mod log;
pub mod matcher;
pub mod model;
mod net;
mod pdf;
pub mod pen;
pub mod reader;
mod readwise;
pub mod server;
pub mod text;
mod tree;
mod zotero;

pub use net::{newer, request, Addresses};
pub use pdf::use_library as use_pdf_library;

use std::sync::{Mutex, MutexGuard};

pub const NAME: &str = "Analog to Digital Highlighter";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO: &str = "Perlsowisdom/analog-to-digital-highlighter";

/// Locks, also after a crash elsewhere: everything behind a lock here stays usable.
pub fn lock<T: ?Sized>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// Rounds to a number of decimals, by the number's exact value.
pub fn round(value: f64, decimals: usize) -> f64 {
    format!("{value:.decimals$}").parse().unwrap_or(value)
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}
