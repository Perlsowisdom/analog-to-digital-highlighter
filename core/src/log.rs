//! Notes for whoever looks into a problem. Each device keeps them its own way.

use std::sync::OnceLock;

static KEEPER: OnceLock<fn(&str)> = OnceLock::new();

/// Sends the notes, crashes included, somewhere else than the console.
pub fn keep_with(keeper: fn(&str)) {
    if KEEPER.set(keeper).is_ok() {
        std::panic::set_hook(Box::new(|crash| note(&format!("Crash: {crash}"))));
    }
}

pub fn note(text: &str) {
    match KEEPER.get() {
        Some(keeper) => keeper(text),
        None => eprintln!("{text}"),
    }
}
