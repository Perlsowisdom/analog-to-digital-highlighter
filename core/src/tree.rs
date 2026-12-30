//! Reads XHTML and HTML into elements.
//!
//! Comments and processing instructions stay in the tree, because places in an EPUB are counted
//! around them. HTML and broken XHTML are read by simple, forgiving rules, which have to stay the
//! same: places that were sent to an app before are recognised by where they are in the text.

use crate::text;

/// Deeper than this, elements are left out. Real books stay far below it.
const DEEPEST: usize = 500;

#[derive(Default)]
pub struct Node {
    /// '' for a comment or a processing instruction.
    pub name: String,
    pub space: String,
    pub attributes: Vec<(String, String)>,
    pub text: String,
    /// The text after it, up to its next sibling.
    pub tail: String,
    pub children: Vec<usize>,
}

pub struct Tree {
    pub nodes: Vec<Node>,
    pub root: usize,
}

impl Tree {
    /// An element's name, '' for a comment.
    pub fn name(&self, id: usize) -> String {
        self.nodes[id].name.to_lowercase()
    }

    pub fn is_element(&self, id: usize) -> bool {
        !self.nodes[id].name.is_empty()
    }

    pub fn get(&self, id: usize, attribute: &str) -> Option<&str> {
        self.nodes[id].attributes.iter().find(|a| a.0 == attribute).map(|a| a.1.as_str())
    }

    /// The node and everything in it, in the book's order.
    pub fn all(&self, id: usize) -> Vec<usize> {
        let (mut out, mut todo) = (Vec::new(), vec![id]);
        while let Some(id) = todo.pop() {
            out.push(id);
            todo.extend(self.nodes[id].children.iter().rev());
        }
        out
    }

    /// The elements with a name anywhere inside.
    pub fn inside(&self, id: usize, name: &str) -> Vec<usize> {
        self.all(id).into_iter().skip(1).filter(|&n| self.nodes[n].name == name).collect()
    }

    pub fn child(&self, id: usize, name: &str) -> Option<usize> {
        self.nodes[id].children.iter().copied().find(|&n| self.nodes[n].name == name)
    }

    /// All the text of the elements inside.
    pub fn words(&self, id: usize) -> String {
        fn add(tree: &Tree, id: usize, out: &mut String) {
            if tree.is_element(id) {
                *out += &tree.nodes[id].text;
                for &child in &tree.nodes[id].children {
                    add(tree, child, out);
                    *out += &tree.nodes[child].tail;
                }
            }
        }
        let mut out = String::new();
        add(self, id, &mut out);
        out
    }
}

/// The root element. Broken XHTML is read the forgiving way.
pub fn parse_xml(data: &[u8]) -> Tree {
    let wide = data.starts_with(b"\xff\xfe") || data.starts_with(b"\xfe\xff");
    let plain = |text: String| if wide { text } else { plain_entities(&text) };
    strict(data).and_then(|text| read_xml(&one_line_end(&plain(text)))).unwrap_or_else(|| parse_html(&plain(decode(data))))
}

fn one_line_end(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// &nbsp; and the like, which are not XML, as the characters they stand for.
fn plain_entities(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        let length = 1 + rest[1..].bytes().take(32).take_while(u8::is_ascii_alphanumeric).count();
        let name = rest.get(1..length + 1).filter(|n| n.ends_with(';') && !n.starts_with(|c: char| c.is_ascii_digit()));
        match name.filter(|n| !matches!(*n, "amp;" | "lt;" | "gt;" | "quot;" | "apos;")).and_then(text::entity) {
            Some(chars) => {
                chars.chars().for_each(|c| out += &format!("&#{};", c as u32));
                rest = &rest[length + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// The name of the encoding that a file says it is in, within its first bytes.
fn said_encoding(data: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let word = |from: usize| {
        let name = &data[from..];
        let end = name.iter().position(|b| !(b.is_ascii_alphanumeric() || b"._-".contains(b))).unwrap_or(name.len());
        encoding_rs::Encoding::for_label(&name[..end])
    };
    let quoted = |at: usize| at + matches!(data.get(at), Some(b'"' | b'\'')) as usize;
    let start = &data[..data.len().min(200)];
    if let Some(xml) = memchr::memmem::find(start, b"<?xml") {
        let end = start[xml..].iter().position(|&b| b == b'>').map_or(start.len(), |n| xml + n);
        if let Some(at) = memchr::memmem::find(&start[xml..end], b"encoding=") {
            return word(quoted(xml + at + 9));
        }
    }
    let at = memchr::memmem::find(&data[..data.len().min(2000)], b"charset=")?;
    word(quoted(at + 8))
}

/// The text of an XML file, or None if it breaks its own encoding.
fn strict(data: &[u8]) -> Option<String> {
    let said = || data.starts_with(b"<?xml").then(|| said_encoding(data)).flatten().unwrap_or(encoding_rs::UTF_8);
    let (encoding, mark) = encoding_rs::Encoding::for_bom(data).unwrap_or_else(|| (said(), 0));
    encoding.decode_without_bom_handling_and_without_replacement(&data[mark..]).map(|text| text.into_owned())
}

fn decode(data: &[u8]) -> String {
    if let Some(text) = strict(data) {
        return text;
    }
    let said = said_encoding(data).unwrap_or(encoding_rs::UTF_8);
    match said.decode_without_bom_handling_and_without_replacement(data) {
        Some(text) => text.into_owned(),
        None => String::from_utf8_lossy(data).into_owned(),
    }
}

fn read_xml(source: &str) -> Option<Tree> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let document = roxmltree::Document::parse_with_options(source, options).ok()?;
    let mut tree = Tree { nodes: Vec::new(), root: 0 };
    let mut todo = vec![(document.root_element(), None::<usize>, 0)];
    while let Some((from, parent, depth)) = todo.pop() {
        if from.is_text() {
            let parent = parent?;
            let last = tree.nodes[parent].children.last().copied();
            let to = &mut tree.nodes[last.unwrap_or(parent)];
            let to = if last.is_some() { &mut to.tail } else { &mut to.text };
            *to += from.text().unwrap_or("");
            continue;
        }
        if depth > DEEPEST {
            return None;
        }
        let id = tree.nodes.len();
        tree.nodes.push(if from.is_element() {
            Node {
                name: from.tag_name().name().into(),
                space: from.tag_name().namespace().unwrap_or("").into(),
                attributes: from
                    .attributes()
                    .filter(|a| a.namespace().is_none())
                    .map(|a| (a.name().into(), a.value().into()))
                    .collect(),
                ..Default::default()
            }
        } else {
            Node { text: from.text().unwrap_or("").into(), ..Default::default() }
        });
        if let Some(parent) = parent {
            tree.nodes[parent].children.push(id);
        }
        if from.is_element() {
            let children: Vec<_> = from.children().collect();
            todo.extend(children.into_iter().rev().map(|child| (child, Some(id), depth + 1)));
        }
    }
    Some(tree)
}

// ---- the forgiving way ----

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr",
];
const ENDS_P: &[&str] = &[
    "p", "div", "ul", "ol", "dl", "table", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "section", "article",
    "aside", "header", "footer", "figure", "pre", "hr", "nav", "main",
];

/// Opening one of these ends an open one of the same group, unless that is outside of these.
fn ends(name: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match name {
        "p" => (&["p"], &[]),
        "li" => (&["li"], &["ul", "ol"]),
        "dt" | "dd" => (&["dt", "dd"], &["dl"]),
        "tr" => (&["tr", "td", "th"], &["table"]),
        "td" | "th" => (&["td", "th"], &["table"]),
        "option" => (&["option"], &[]),
        _ => return None,
    })
}

struct Builder {
    nodes: Vec<Node>,
    open: Vec<usize>,
}

impl Builder {
    fn add(&mut self, node: Node) -> usize {
        let id = self.nodes.len();
        self.nodes.push(node);
        let parent = self.open[self.open.len() - 1];
        self.nodes[parent].children.push(id);
        id
    }

    fn end(&mut self, which: &[&str], stop: &[&str]) {
        for i in (1..self.open.len()).rev() {
            let here = self.nodes[self.open[i]].name.as_str();
            if which.contains(&here) {
                return self.open.truncate(i);
            }
            if stop.contains(&here) {
                return;
            }
        }
    }

    fn start_tag(&mut self, name: &str, attributes: Vec<(String, String)>, closed: bool) {
        if ENDS_P.contains(&name) {
            self.end(&["p"], &["td", "th", "li", "div", "section", "body"]);
        }
        if let Some((which, stop)) = ends(name) {
            self.end(which, stop);
        }
        let id = self.add(Node { name: name.into(), attributes, ..Default::default() });
        if !closed && !VOID.contains(&name) && self.open.len() < DEEPEST {
            self.open.push(id);
        }
    }

    fn end_tag(&mut self, name: &str) {
        if let Some(i) = (1..self.open.len()).rev().find(|&i| self.nodes[self.open[i]].name == name) {
            self.open.truncate(i);
        }
    }

    fn text(&mut self, text: &str) {
        let here = self.open[self.open.len() - 1];
        match self.nodes[here].children.last().copied() {
            Some(last) => self.nodes[last].tail += text,
            None => self.nodes[here].text += text,
        }
    }

    fn comment(&mut self, text: &str) {
        self.add(Node { text: text.into(), ..Default::default() });
    }
}

fn blank(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\r' | b'\x0c' | b' ')
}

/// An attribute: its name, its value if it has one, and where it ends.
struct Attribute {
    name: (usize, usize),
    value: Option<(usize, usize)>,
    end: usize,
}

fn attribute(s: &[u8], at: usize) -> Option<Attribute> {
    let first = *s.get(at)?;
    let before = *s.get(at.checked_sub(1)?)?;
    if blank(first) || matches!(first, b'/' | b'>') || !(blank(before) || matches!(before, b'\'' | b'"' | b'/')) {
        return None;
    }
    let run = |from: usize, stop: &dyn Fn(u8) -> bool| s[from..].iter().position(|&b| stop(b)).map_or(s.len(), |n| from + n);
    let end = run(at + 1, &|b| blank(b) || matches!(b, b'/' | b'=' | b'>'));
    let name = (at, end);
    let equals = run(end, &|b| !blank(b));
    if s.get(equals) != Some(&b'=') {
        return Some(Attribute { name, value: None, end });
    }
    let from = run(equals + 1, &|b| !blank(b));
    if let Some(&quote @ (b'\'' | b'"')) = s.get(from) {
        return Some(match s[from + 1..].iter().position(|&b| b == quote) {
            Some(n) => Attribute { name, value: Some((from + 1, from + 1 + n)), end: from + n + 2 },
            // The quotation never ends: then the value is empty, or this isn't one.
            None if from > equals + 1 => Attribute { name, value: Some((from - 1, from - 1)), end: from - 1 },
            None => Attribute { name, value: None, end },
        });
    }
    let end = run(from, &|b| blank(b) || b == b'>');
    Some(Attribute { name, value: Some((from, end)), end })
}

/// Where the tag whose name begins here ends, or None if it doesn't.
fn tag_end(s: &[u8], name: usize) -> Option<usize> {
    let mut at = name_end(s, name);
    loop {
        while at < s.len() && (blank(s[at]) || s[at] == b'/') {
            at += 1;
        }
        match attribute(s, at) {
            Some(a) => at = a.end,
            None => return (s.get(at) == Some(&b'>')).then_some(at + 1),
        }
    }
}

fn name_end(s: &[u8], from: usize) -> usize {
    s[from..].iter().position(|&b| blank(b) || matches!(b, b'/' | b'>')).map_or(s.len(), |n| from + n)
}

/// Past the spaces and slashes after a name or an attribute, but not past the slash of "/>".
fn past(s: &[u8], mut at: usize) -> usize {
    while at < s.len() && (blank(s[at]) || s[at] == b'/' && s.get(at + 1) != Some(&b'>')) {
        at += 1;
    }
    at
}

fn read_html(source: &str, to: &mut Builder) {
    let s = source.as_bytes();
    let find = |what: &str, from: usize| source.get(from..).and_then(|t| t.find(what)).map(|n| from + n);
    let letter = |at: usize| s.get(at).is_some_and(u8::is_ascii_alphabetic);
    // Inside a script and the like, only its own end tag counts. In a title, entities do too.
    let mut only_text: Option<(String, bool)> = None;
    let mut i = 0;
    while i < s.len() {
        let next = match &only_text {
            None => find("<", i),
            Some((name, _)) if name == "plaintext" => None,
            Some((name, _)) => (i..s.len()).find(|&n| {
                let after = n + 2 + name.len();
                s[n..].starts_with(b"</")
                    && s.get(n + 2..after).is_some_and(|t| t.eq_ignore_ascii_case(name.as_bytes()))
                    && s.get(after).is_some_and(|&b| blank(b) || matches!(b, b'/' | b'>'))
            }),
        };
        let j = next.unwrap_or(s.len());
        if j > i {
            match only_text {
                Some((_, false)) => to.text(&source[i..j]),
                _ => to.text(&text::unescape(&source[i..j])),
            }
        }
        i = j;
        if i == s.len() {
            break;
        }
        let rest = &source[i..];
        i = if letter(i + 1) {
            let Some(end) = tag_end(s, i + 1) else { break };
            let name = source[i + 1..name_end(s, i + 1)].to_lowercase();
            let mut attributes = Vec::new();
            let mut k = past(s, name_end(s, i + 1));
            while k < end {
                let Some(a) = attribute(s, k) else { break };
                let value = a.value.map_or(String::new(), |(from, to)| text::unescape_attribute(&source[from..to]));
                attributes.push((source[a.name.0..a.name.1].to_lowercase(), value));
                k = past(s, a.end);
            }
            match source.get(k..end).unwrap_or("").trim() {
                "/>" => to.start_tag(&name, attributes, true),
                ">" => {
                    to.start_tag(&name, attributes, false);
                    match name.as_str() {
                        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" => {
                            only_text = Some((name, false))
                        }
                        "textarea" | "title" => only_text = Some((name, true)),
                        _ => {}
                    }
                }
                _ => to.text(&source[i..end]),
            }
            end
        } else if rest.starts_with("</") {
            match find(">", i + 2) {
                None if letter(i + 2) => break,
                None if rest.len() == 2 => {
                    to.text("</");
                    break;
                }
                None => {
                    to.comment(&rest[2..]);
                    break;
                }
                Some(_) if letter(i + 2) => {
                    let Some(end) = tag_end(s, i + 2) else { break };
                    to.end_tag(&source[i + 2..name_end(s, i + 2)].to_lowercase());
                    only_text = None;
                    end
                }
                Some(end) => {
                    if end > i + 2 {
                        to.comment(&source[i + 2..end]);
                    }
                    end + 1
                }
            }
        } else if let Some(inside) = rest.strip_prefix("<!--") {
            if let Some(skip) = [">", "->"].iter().find(|e| inside.starts_with(**e)) {
                to.comment("");
                i + 4 + skip.len()
            } else {
                let ends = [inside.find("-->").map(|n| (n, 3)), inside.find("--!>").map(|n| (n, 4))];
                match ends.into_iter().flatten().min() {
                    Some((n, long)) => {
                        to.comment(&inside[..n]);
                        i + 4 + n + long
                    }
                    None => {
                        let cut = ["--!", "--", "-"].iter().find_map(|e| inside.strip_suffix(e));
                        to.comment(cut.unwrap_or(inside));
                        break;
                    }
                }
            }
        } else if rest.starts_with("<?") {
            let end = find(">", i + 2);
            to.comment(&source[i + 2..end.unwrap_or(s.len())]);
            end.map_or(s.len(), |n| n + 1)
        } else if rest.starts_with("<![CDATA[") {
            find("]]>", i + 9).map_or(s.len(), |n| n + 3)
        } else if rest.starts_with("<!") {
            let end = find(">", i + 2);
            if !rest.get(..9).is_some_and(|t| t.eq_ignore_ascii_case("<!doctype")) {
                to.comment(&source[i + 2..end.unwrap_or(s.len())]);
            }
            end.map_or(s.len(), |n| n + 1)
        } else {
            to.text("<");
            i + 1
        };
    }
}

/// The root element, always with a body.
pub fn parse_html(source: &str) -> Tree {
    let mut to = Builder { nodes: vec![Node { name: "top".into(), ..Default::default() }], open: vec![0] };
    read_html(&one_line_end(source), &mut to);
    let mut tree = Tree { nodes: to.nodes, root: 0 };
    let is_body = |tree: &Tree, id: usize| tree.nodes[id].name == "body";
    let whole = tree.nodes[0].children.iter().copied().find(|&el| {
        matches!(tree.nodes[el].name.as_str(), "package" | "ncx" | "container")
            || tree.nodes[el].children.iter().any(|&child| is_body(&tree, child))
    });
    if let Some(root) = whole {
        tree.root = root;
        return tree;
    }
    let body = tree.all(0).into_iter().find(|&el| is_body(&tree, el)).unwrap_or(0);
    tree.nodes[body].name = "body".into();
    tree.root = tree.nodes.len();
    tree.nodes.push(Node { name: "html".into(), children: vec![body], ..Default::default() });
    tree
}
