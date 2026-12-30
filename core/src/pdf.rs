//! Reads PDF files with PDFium. Its library is loaded from a file beside the app.

use crate::matcher::{Section, Span};
use crate::text::is_space;
use libloading::Library;
use serde_json::{json, Map, Value};
use std::ffi::{c_char, c_double, c_float, c_int, c_uint, c_ulong, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

type Pointer = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Box4 {
    left: c_float,
    top: c_float,
    right: c_float,
    bottom: c_float,
}

macro_rules! pdfium {
    ($($name:ident: fn($($kind:ty),*) $(-> $out:ty)?;)*) => {
        /// The functions of PDFium that this needs.
        #[allow(non_snake_case)]
        struct Pdfium {
            $($name: unsafe extern "system" fn($($kind),*) $(-> $out)?,)*
            _library: Library,
        }
        impl Pdfium {
            fn load(path: &Path) -> Result<Self, libloading::Error> {
                // SAFETY: the types above are those of PDFium's own headers.
                unsafe {
                    let library = Library::new(path)?;
                    Ok(Pdfium { $($name: *library.get(stringify!($name).as_bytes())?,)* _library: library })
                }
            }
        }
    };
}

pdfium! {
    FPDF_InitLibrary: fn();
    FPDF_LoadMemDocument64: fn(*const c_void, usize, *const c_char) -> Pointer;
    FPDF_CloseDocument: fn(Pointer);
    FPDF_GetLastError: fn() -> c_ulong;
    FPDF_GetPageCount: fn(Pointer) -> c_int;
    FPDF_GetMetaText: fn(Pointer, *const c_char, Pointer, c_ulong) -> c_ulong;
    FPDF_GetPageLabel: fn(Pointer, c_int, Pointer, c_ulong) -> c_ulong;
    FPDF_LoadPage: fn(Pointer, c_int) -> Pointer;
    FPDF_ClosePage: fn(Pointer);
    FPDFPage_GetMediaBox: fn(Pointer, *mut c_float, *mut c_float, *mut c_float, *mut c_float) -> c_int;
    FPDFText_LoadPage: fn(Pointer) -> Pointer;
    FPDFText_ClosePage: fn(Pointer);
    FPDFText_CountChars: fn(Pointer) -> c_int;
    FPDFText_GetUnicode: fn(Pointer, c_int) -> c_uint;
    FPDFText_GetLooseCharBox: fn(Pointer, c_int, *mut Box4) -> c_int;
    FPDFText_GetCharAngle: fn(Pointer, c_int) -> c_float;
}

const WRONG_PASSWORD: c_ulong = 4;

static LIBRARY: Mutex<Option<PathBuf>> = Mutex::new(None);
/// PDFium does one thing at a time.
static PDFIUM: Mutex<Option<Pdfium>> = Mutex::new(None);

/// Says where PDFium is. It is loaded for the first PDF.
pub fn use_library(path: &Path) {
    *crate::lock(&LIBRARY) = Some(path.into());
}

fn with_pdfium<T>(what: impl FnOnce(&Pdfium) -> T) -> Result<T, String> {
    let mut loaded = crate::lock(&PDFIUM);
    if loaded.is_none() {
        let path = crate::lock(&LIBRARY).clone().unwrap_or_default();
        let pdfium = Pdfium::load(&path).map_err(|e| {
            crate::log::note(&format!("PDFium didn't load: {e}"));
            "The part of the app that reads PDFs didn't start. Install the app again."
        })?;
        // SAFETY: called once, before anything else.
        unsafe { (pdfium.FPDF_InitLibrary)() };
        *loaded = Some(pdfium);
    }
    match loaded.as_ref() {
        Some(pdfium) => Ok(what(pdfium)),
        None => Err("The part of the app that reads PDFs didn't start.".into()),
    }
}

/// Text that PDFium gives as UTF-16, in a buffer of the size it asks for.
fn text(ask: impl Fn(Pointer, c_ulong) -> c_ulong) -> String {
    let size = ask(std::ptr::null_mut(), 0) as usize;
    let mut buffer = vec![0u16; size.div_ceil(2)];
    ask(buffer.as_mut_ptr().cast(), size as c_ulong);
    buffer.pop(); // the end mark
    String::from_utf16_lossy(&buffer)
}

/// A page with its text, closed when it is no longer needed.
struct Page<'a> {
    pdfium: &'a Pdfium,
    page: Pointer,
    text: Pointer,
}

impl<'a> Page<'a> {
    /// document: open, and staying open for as long as the page.
    fn open(pdfium: &'a Pdfium, document: Pointer, number: usize) -> Option<Self> {
        // SAFETY: the document is open, and what is opened here is closed once, in drop.
        unsafe {
            let page = (pdfium.FPDF_LoadPage)(document, number as c_int);
            if page.is_null() {
                return None;
            }
            let text = (pdfium.FPDFText_LoadPage)(page);
            if text.is_null() {
                (pdfium.FPDF_ClosePage)(page);
                return None;
            }
            Some(Page { pdfium, page, text })
        }
    }

    /// One letter for each of PDFium's, so that a place in the text is also a letter on the page.
    fn letters(&self) -> Vec<char> {
        // SAFETY: the page is open, and the numbers are within its text.
        let count = unsafe { (self.pdfium.FPDFText_CountChars)(self.text) };
        (0..count)
            .map(|i| match unsafe { (self.pdfium.FPDFText_GetUnicode)(self.text, i) } {
                0 | 0xffff => ' ',
                2 | 0xfffe => '-',
                code => char::from_u32(code).unwrap_or('\u{fffd}'),
            })
            .collect()
    }

    fn top_edge(&self) -> f64 {
        let (mut left, mut bottom, mut right, mut top) = (0.0, 0.0, 0.0, 0.0);
        // SAFETY: the page is open.
        let ok = unsafe { (self.pdfium.FPDFPage_GetMediaBox)(self.page, &mut left, &mut bottom, &mut right, &mut top) };
        if ok != 0 { top as f64 } else { 792.0 }
    }

    /// Left, bottom, right and top of a letter, and the angle it stands at.
    fn letter(&self, i: usize) -> Option<([f64; 4], f64)> {
        let mut b = Box4::default();
        // SAFETY: the page is open.
        let (ok, angle) = unsafe {
            let ok = (self.pdfium.FPDFText_GetLooseCharBox)(self.text, i as c_int, &mut b);
            (ok, (self.pdfium.FPDFText_GetCharAngle)(self.text, i as c_int) as c_double)
        };
        (ok != 0).then_some(([b.left as f64, b.bottom as f64, b.right as f64, b.top as f64], angle))
    }
}

impl Drop for Page<'_> {
    fn drop(&mut self) {
        // SAFETY: both were opened in open() and are closed only here.
        unsafe {
            (self.pdfium.FPDFText_ClosePage)(self.text);
            (self.pdfium.FPDF_ClosePage)(self.page);
        }
    }
}

pub struct Pdf {
    document: Pointer,
    labels: Vec<String>,
    /// PDFium reads from this for as long as the document is open.
    _data: Vec<u8>,
}

// SAFETY: the document is only used while PDFIUM is locked.
unsafe impl Send for Pdf {}
unsafe impl Sync for Pdf {}

impl Drop for Pdf {
    fn drop(&mut self) {
        // SAFETY: the document is open until here.
        let _ = with_pdfium(|pdfium| unsafe { (pdfium.FPDF_CloseDocument)(self.document) });
    }
}

pub fn read(data: Vec<u8>) -> Result<(Pdf, String, String, Vec<Section>), String> {
    let (document, why) = with_pdfium(|pdfium| unsafe {
        // SAFETY: the data goes into Pdf below, or the document didn't open.
        let document = (pdfium.FPDF_LoadMemDocument64)(data.as_ptr().cast(), data.len(), std::ptr::null());
        (document, if document.is_null() { (pdfium.FPDF_GetLastError)() } else { 0 })
    })?;
    if document.is_null() {
        return Err(if why == WRONG_PASSWORD {
            "This PDF needs a password, so its text can't be read."
        } else {
            "This file isn't a readable PDF."
        }
        .into());
    }
    let mut pdf = Pdf { document, labels: Vec::new(), _data: data };
    let (title, author, sections) = with_pdfium(|pdfium| {
        // SAFETY: the document is open.
        let about = |key: &CStr| text(|to, size| unsafe { (pdfium.FPDF_GetMetaText)(document, key.as_ptr(), to, size) });
        let count = unsafe { (pdfium.FPDF_GetPageCount)(document) }.max(0) as usize;
        let mut sections = Vec::with_capacity(count);
        for n in 0..count {
            let mut label = text(|to, size| unsafe { (pdfium.FPDF_GetPageLabel)(document, n as c_int, to, size) });
            if label.is_empty() {
                label = (n + 1).to_string();
            }
            let raw = Page::open(pdfium, document, n).map_or(Vec::new(), |page| page.letters());
            sections.push(Section { raw, title: format!("Page {label}"), size: 1, ..Default::default() });
            pdf.labels.push(label);
        }
        (about(c"Title"), about(c"Author"), sections)
    })?;
    Ok((pdf, title, author, sections))
}

impl Pdf {
    /// The highlight's boxes, one for each line, in the PDF's own measure from the bottom left.
    pub fn zotero(&self, section: &Section, span: &Span) -> Result<Map<String, Value>, String> {
        let mut lines: Vec<[f64; 4]> = Vec::new();
        let top_edge = with_pdfium(|pdfium| {
            let Some(page) = Page::open(pdfium, self.document, span.section) else { return 0.0 };
            for i in (span.start..span.end).filter(|&i| !is_space(section.raw[i])) {
                let Some((new, angle)) = page.letter(i) else { continue };
                if new[2] <= new[0] || new[3] <= new[1] {
                    continue;
                }
                // Along the line and across it: a sideways page has lines that run up or down.
                let sideways = angle.sin().abs() > 0.7;
                let across = if sideways { 0 } else { 1 };
                let thick = new[across + 2] - new[across];
                match lines.last_mut() {
                    Some(line)
                        if new[across + 2].min(line[across + 2]) - new[across].max(line[across])
                            > 0.5 * thick.min(line[across + 2] - line[across])
                            && (sideways || angle.cos() < 0.0 || new[0] >= line[2] - thick) =>
                    {
                        *line = [line[0].min(new[0]), line[1].min(new[1]), line[2].max(new[2]), line[3].max(new[3])];
                    }
                    _ => lines.push(new),
                }
            }
            page.top_edge()
        })?;
        if lines.is_empty() {
            return Err("That passage has no place on the page.".into());
        }
        let highest = lines.iter().map(|r| r[3]).fold(f64::MIN, f64::max);
        let rects: Vec<[f64; 4]> = lines.iter().map(|r| r.map(|v| crate::round(v, 3))).collect();
        Ok(crate::net::object(json!({
            "annotationPageLabel": self.labels[span.section],
            "annotationSortIndex": format!("{:05}|{:06}|{:05}", span.section, span.start,
                                           (top_edge - highest).floor().max(0.0) as u64),
            "annotationPosition": json!({"pageIndex": span.section, "rects": rects}).to_string(),
        })))
    }
}
