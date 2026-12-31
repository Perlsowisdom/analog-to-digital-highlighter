//! Elsewhere than on Windows the app runs only for trying it out: without a pen, and forgetting its sign-ins.

use highlighter::app::Device;
use highlighter::pen::{Link, Pen};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

static KEPT: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

struct NoPen(Weak<Pen>);

impl Link for NoPen {
    fn start(&self) {
        if let Some(pen) = self.0.upgrade() {
            pen.tell("looking", "The pen only connects on Windows and Android.");
        }
    }

    fn stop(&self) {}
}

impl Device for super::Computer {
    fn kind(&self) -> &'static str {
        "computer"
    }

    fn folder(&self) -> PathBuf {
        super::folder()
    }

    fn link(&self, pen: &Arc<Pen>) -> Box<dyn Link> {
        Box::new(NoPen(Arc::downgrade(pen)))
    }

    fn secret(&self, name: &str) -> Option<String> {
        highlighter::lock(&KEPT).as_ref()?.get(name).cloned()
    }

    fn keep(&self, name: &str, value: Option<&str>) {
        let mut kept = highlighter::lock(&KEPT);
        let kept = kept.get_or_insert_default();
        match value {
            Some(value) => kept.insert(name.into(), value.into()),
            None => kept.remove(name),
        };
    }

    fn show(&self) -> bool {
        super::show_window()
    }
}
