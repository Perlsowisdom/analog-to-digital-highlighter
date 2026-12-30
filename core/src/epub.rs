//! Reads EPUB files, and names places in them the way EPUB readers do.

use crate::matcher::{Section, Span};
use crate::net::unquote;
use crate::text::{tidy_trim, utf16};
use crate::tree::{parse_xml, Tree};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Cursor, Read};

const BLOCKS: &[&str] = &[
    "p", "div", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "br", "tr", "td", "th", "table",
    "section", "article", "aside", "header", "footer", "figure", "figcaption", "pre", "dt", "dd", "dl", "hr", "body",
    "nav", "main",
];
const DUBLIN_CORE: &str = "http://purl.org/dc/elements/1.1/";
/// A chapter bigger than this isn't text.
const BIGGEST: u64 = 200_000_000;

struct TextNode {
    /// Where it begins in the section's raw text.
    at: usize,
    /// CFI steps from the root element, the text step last.
    path: Vec<usize>,
}

/// The body's text, with each text node's CFI path.
#[derive(Default)]
pub struct Read1 {
    pub section: Section,
    nodes: Vec<TextNode>,
    /// The text before the body, as Zotero counts it.
    lead: usize,
}

pub fn read_section(tree: &Tree) -> Read1 {
    let mut out = Read1::default();
    let mut step = 0;
    for &child in &tree.nodes[tree.root].children {
        if !tree.is_element(child) {
            continue;
        }
        step += 1;
        match tree.name(child).as_str() {
            "body" => {
                walk(tree, child, &mut vec![2 * step], &mut out);
                break;
            }
            "head" => {
                let counted = tree.all(child).into_iter().filter(|&e| !matches!(tree.name(e).as_str(), "title" | "style"));
                out.lead += counted.map(|e| tree.nodes[e].text.encode_utf16().count()).sum::<usize>();
            }
            _ => {}
        }
    }
    out
}

fn walk(tree: &Tree, id: usize, path: &mut Vec<usize>, out: &mut Read1) {
    fn add(text: &str, step: usize, path: &[usize], out: &mut Read1) {
        let mut path = path.to_vec();
        path.push(step);
        out.nodes.push(TextNode { at: out.section.raw.len(), path });
        out.section.raw.extend(text.chars());
    }
    let (el, name) = (&tree.nodes[id], tree.name(id));
    let block = BLOCKS.contains(&name.as_str());
    let begun = out.section.raw.len();
    if block {
        out.section.breaks.insert(begun);
    }
    let (mut texts, mut elements) = (0, 0);
    if !el.text.is_empty() {
        add(&el.text, 1, path, out);
        texts = 1;
    }
    for &child in &el.children {
        if tree.is_element(child) {
            elements += 1;
            path.push(2 * elements);
            walk(tree, child, path, out);
            path.pop();
        }
        if !tree.nodes[child].tail.is_empty() {
            add(&tree.nodes[child].tail, 2 * texts + 1, path, out);
            texts += 1;
        }
    }
    let end = out.section.raw.len();
    if matches!(name.as_str(), "script" | "style") && end > begun {
        out.section.hidden.push((begun, end));
    }
    if block {
        out.section.breaks.insert(end);
    }
}

pub struct Epub {
    /// Of each section.
    nodes: Vec<Vec<TextNode>>,
    leads: Vec<usize>,
    bases: Vec<String>,
    /// The name of each section's file.
    pub files: Vec<String>,
}

type Zip = zip::ZipArchive<Cursor<Vec<u8>>>;

fn file(zip: &mut Zip, name: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    zip.by_name(name).ok()?.take(BIGGEST).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Whether the file that says what is encrypted names a chapter.
fn locked(list: &[u8]) -> bool {
    let list = String::from_utf8_lossy(list).to_ascii_lowercase();
    list.split("cipherreference").skip(1).any(|part| {
        let tag = part.split('>').next().unwrap_or("");
        let Some(uri) = tag.split("uri=").nth(1) else { return false };
        let name = uri.trim_start_matches(['"', '\'']).split(['"', '\'']).next().unwrap_or("");
        [".html", ".htm", ".xhtml", ".xhtm"].iter().any(|e| name.ends_with(e))
    })
}

/// A path without its . and .. parts, from a folder.
fn joined(folder: &str, href: &str) -> String {
    let href = unquote(href.split('#').next().unwrap_or(""));
    let whole = if href.starts_with('/') || folder.is_empty() { href } else { format!("{folder}/{href}") };
    let mut out: Vec<&str> = Vec::new();
    for part in whole.split('/') {
        match part {
            "" | "." => {}
            ".." if out.last().is_some_and(|p| *p != "..") => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out.join("/")
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

pub fn read(data: Vec<u8>) -> Result<(Epub, String, String, Vec<Section>), String> {
    let mut zip = Zip::new(Cursor::new(data)).map_err(|_| "This file isn't a readable EPUB.")?;
    if file(&mut zip, "META-INF/encryption.xml").is_some_and(|list| locked(&list)) {
        return Err("This EPUB is copy-protected (DRM), so its text can't be read.".into());
    }
    unpack(&mut zip).ok_or_else(|| "This file isn't a readable EPUB.".into())
}

fn unpack(zip: &mut Zip) -> Option<(Epub, String, String, Vec<Section>)> {
    let container = parse_xml(&file(zip, "META-INF/container.xml")?);
    let opf_path = container.get(*container.inside(container.root, "rootfile").first()?, "full-path")?.to_owned();
    let opf = parse_xml(&file(zip, &opf_path)?);
    let about = |name: &str| {
        let el = opf.inside(opf.root, name).into_iter().find(|&el| opf.nodes[el].space == DUBLIN_CORE);
        el.map_or(String::new(), |el| opf.words(el).trim().to_owned())
    };
    let (title, author) = (about("title"), about("creator"));
    let items: Vec<usize> = opf
        .inside(opf.root, "manifest")
        .into_iter()
        .flat_map(|m| opf.nodes[m].children.iter().copied().filter(|&i| opf.nodes[i].name == "item"))
        .collect();
    let by_id: HashMap<&str, usize> = items.iter().filter_map(|&i| Some((opf.get(i, "id")?, i))).collect();
    let spine = *opf.inside(opf.root, "spine").first()?;
    // Zotero numbers chapters by the spine's place in the package file.
    let place = opf.nodes[opf.root].children.iter().filter(|&&c| opf.is_element(c)).position(|&c| c == spine)?;
    let package_step = 2 * (place + 1);
    let base = folder(&opf_path);
    let titles = contents(zip, &opf, &items, &by_id, spine, base);

    let mut epub = Epub { nodes: Vec::new(), leads: Vec::new(), bases: Vec::new(), files: Vec::new() };
    let (mut sections, mut heading) = (Vec::new(), String::new());
    let chapters = opf.nodes[spine].children.iter().filter(|&&r| opf.nodes[r].name == "itemref");
    for (n, &chapter) in chapters.enumerate() {
        let item = opf.get(chapter, "idref").and_then(|id| by_id.get(id));
        let path = item.and_then(|&i| opf.get(i, "href")).map_or(String::new(), |href| joined(base, href));
        let mut part = Read1::default();
        if let Some(body) = file(zip, &path) {
            part = read_section(&parse_xml(&body));
            part.section.size = body.len();
        } else {
            part.section.size = 1;
        }
        if let Some(title) = titles.get(&path) {
            heading = title.clone();
        }
        part.section.title = heading.clone();
        sections.push(part.section);
        epub.nodes.push(part.nodes);
        epub.leads.push(part.lead);
        epub.files.push(path);
        epub.bases.push(format!("/{package_step}/{}", 2 * (n + 1)));
    }
    Some((epub, title, author, sections))
}

/// The title of each chapter file, from the table of contents.
fn contents(zip: &mut Zip, opf: &Tree, items: &[usize], by_id: &HashMap<&str, usize>, spine: usize, base: &str)
    -> HashMap<String, String> {
    let mut out = HashMap::new();
    let nav = items.iter().copied().find(|&i| {
        opf.get(i, "properties").is_some_and(|p| p.split_ascii_whitespace().any(|p| p == "nav"))
    });
    let item = nav.or_else(|| by_id.get(opf.get(spine, "toc")?).copied());
    let Some(path) = item.and_then(|i| opf.get(i, "href")).map(|href| joined(base, href)) else { return out };
    let Some(data) = file(zip, &path) else { return out };
    let tree = parse_xml(&data);
    let pairs: Vec<(Option<&str>, String)> = if nav.is_some() {
        let links = tree.inside(tree.root, "nav").into_iter().flat_map(|nav| tree.inside(nav, "a"));
        links.map(|a| (tree.get(a, "href"), tree.words(a))).collect()
    } else {
        let points = tree.inside(tree.root, "navPoint").into_iter();
        points
            .filter_map(|p| {
                let (content, label) = (tree.child(p, "content")?, tree.child(p, "navLabel")?);
                Some((tree.get(content, "src"), tree.words(label)))
            })
            .collect()
    };
    for (href, text) in pairs {
        if let Some(href) = href.filter(|h| !h.is_empty()) {
            out.entry(joined(folder(&path), href)).or_insert_with(|| tidy_trim(text.chars()));
        }
    }
    out
}

impl Epub {
    /// The place as an EPUB CFI, for a range.
    fn cfi(&self, sections: &[Section], span: &Span) -> String {
        let (nodes, raw) = (&self.nodes[span.section], &sections[span.section].raw);
        // The text node that holds a place, and how far into it that is.
        let point = |at: usize, end: usize| {
            let node = &nodes[nodes.partition_point(|n| n.at + end <= at).saturating_sub(1)];
            (&node.path, utf16(&raw[node.at..at]))
        };
        let ((a, i), (b, j)) = (point(span.start, 0), point(span.end, 1));
        let most = a.len().min(b.len()) - 1;
        let shared = (0..most).take_while(|&n| a[n] == b[n]).count();
        let steps = |path: &[usize]| path.iter().map(|s| format!("/{s}")).collect::<String>();
        let base = &self.bases[span.section];
        format!("epubcfi({base}!{},{}:{i},{}:{j})", steps(&a[..shared]), steps(&a[shared..]), steps(&b[shared..]))
    }

    pub fn zotero(&self, sections: &[Section], span: &Span) -> Map<String, Value> {
        let offset = self.leads[span.section] + utf16(&sections[span.section].raw[..span.start]);
        let position = json!({
            "type": "FragmentSelector",
            "conformsTo": "http://www.idpf.org/epub/linking/cfi/epub-cfi.html",
            "value": self.cfi(sections, span),
        });
        crate::net::object(json!({
            "annotationPageLabel": "",
            "annotationSortIndex": format!("{:05}|{offset:08}", span.section),
            "annotationPosition": position.to_string(),
        }))
    }
}

pub fn bookfusion(sections: &[Section], span: &Span) -> Map<String, Value> {
    let s = &sections[span.section];
    let size = |all: &[Section]| all.iter().map(|s| s.size).sum::<usize>() as f64;
    let done = size(&sections[..span.section]) + (s.size * span.start) as f64 / s.raw.len().max(1) as f64;
    let mut out = crate::net::object(json!({
        "chapter_index": span.section,
        "position_percentage": crate::round(100.0 * done / size(sections), 4),
        "start_offset": utf16(&s.raw[..span.start]),
        "end_offset": utf16(&s.raw[..span.end]),
    }));
    if !s.title.is_empty() {
        out.insert("chapter_title".into(), s.title.clone().into());
        out.insert("chapter_path".into(), json!([s.title]));
    }
    out
}
