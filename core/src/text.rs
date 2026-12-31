//! What counts as a letter and as a space, and the entities of HTML.

use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

/// A letter or a digit, in any script. Marks and signs are not.
pub fn is_letter(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    matches!(c.general_category_group(), GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number)
}

pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// Letters the pen's text recognition mixes up count as the same.
fn alike(c: char) -> char {
    match c {
        '1' | 'i' => 'l',
        '0' => 'o',
        '5' => 's',
        c => c,
    }
}

/// Hands over the bare letters a character stands for: none for spaces and punctuation.
pub fn fold(c: char, mut each: impl FnMut(char)) {
    if c.is_ascii() {
        if c.is_ascii_alphanumeric() {
            each(alike(c.to_ascii_lowercase()));
        }
        return;
    }
    let bare: String = std::iter::once(c).nfkd().filter(|&c| is_letter(c)).collect();
    bare.to_lowercase().chars().map(alike).for_each(each);
}

pub fn fold_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    text.chars().for_each(|c| fold(c, |f| out.push(f)));
    out
}

/// Every run of spaces as one space.
pub fn tidy(text: impl IntoIterator<Item = char>) -> String {
    let mut out = String::new();
    let mut spaced = false;
    for c in text {
        let space = is_space(c);
        if !space {
            out.push(c);
        } else if !spaced {
            out.push(' ');
        }
        spaced = space;
    }
    out
}

/// The same, without spaces at the ends.
pub fn tidy_trim(text: impl IntoIterator<Item = char>) -> String {
    tidy(text).trim_matches(' ').to_owned()
}

/// Length as JavaScript counts it.
pub fn utf16(text: &[char]) -> usize {
    text.iter().map(|c| c.len_utf16()).sum()
}

/// The names of HTML's entities, sorted, some with and some without a semicolon.
fn entities() -> &'static [(&'static str, String)] {
    static ALL: OnceLock<Vec<(&str, String)>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<_> = include_str!("entities.txt")
            .lines()
            .filter_map(|line| {
                let (name, codes) = line.split_once(' ')?;
                let chars = codes.split(' ').filter_map(|c| char::from_u32(u32::from_str_radix(c, 16).ok()?));
                Some((name, chars.collect()))
            })
            .collect();
        all.sort();
        all
    })
}

pub fn entity(name: &str) -> Option<&'static str> {
    let all = entities();
    all.binary_search_by(|e| e.0.cmp(name)).ok().map(|i| all[i].1.as_str())
}

/// The character that a number in HTML stands for.
fn numbered(digits: &str, base: u32) -> String {
    let value = digits.chars().fold(0u32, |n, c| n.saturating_mul(base).saturating_add(c.to_digit(base).unwrap_or(0)));
    let out = match value {
        0 => '\u{fffd}',
        0x80..=0x9f => {
            // What Windows makes of these.
            let byte = [value as u8];
            return encoding_rs::WINDOWS_1252.decode_without_bom_handling(&byte).0.into_owned();
        }
        0x1..=0x8 | 0xb | 0xe..=0x1f | 0x7f | 0xfdd0..=0xfdef => return String::new(),
        n if n <= 0x10ffff && n & 0xfffe == 0xfffe => return String::new(),
        n => char::from_u32(n).unwrap_or('\u{fffd}'),
    };
    out.to_string()
}

/// A number like #39 or #x27 at the start: what it stands for, and its length without a semicolon.
fn number_at(text: &str) -> Option<(String, usize)> {
    let digits = text.strip_prefix('#')?;
    let (digits, base, skipped) = match digits.strip_prefix(['x', 'X']) {
        Some(rest) => (rest, 16, 2),
        None => (digits, 10, 1),
    };
    let count = digits.bytes().take_while(|b| (*b as char).is_digit(base)).count();
    (count > 0).then(|| (numbered(&digits[..count], base), skipped + count))
}

/// Puts characters in the place of HTML's entities.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at + 1..];
        if let Some((chars, length)) = number_at(rest) {
            out += &chars;
            rest = &rest[length..];
            rest = rest.strip_prefix(';').unwrap_or(rest);
            continue;
        }
        let stop = |c: char| matches!(c, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';');
        let end = rest.char_indices().take(32).find(|&(_, c)| stop(c)).map_or_else(
            || rest.char_indices().nth(32).map_or(rest.len(), |(i, _)| i),
            |(i, _)| i,
        );
        let whole = if end > 0 && rest[end..].starts_with(';') { end + 1 } else { end };
        // The longest name that fits, as HTML says.
        let ends = std::iter::once(whole).chain((2..whole).rev());
        match ends.filter(|&n| rest.is_char_boundary(n)).find_map(|n| entity(&rest[..n]).map(|e| (e, n))) {
            Some((chars, n)) => {
                out += chars;
                rest = &rest[n..];
            }
            None => {
                out.push('&');
                out += &rest[..whole];
                rest = &rest[whole..];
            }
        }
    }
    out + rest
}

/// The same inside an attribute, where a name only counts when it is exact and no = follows.
pub fn unescape_attribute(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at + 1..];
        if let Some((chars, length)) = number_at(rest) {
            out += &chars;
            rest = &rest[length..];
            rest = rest.strip_prefix(';').unwrap_or(rest);
            continue;
        }
        let mut length = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
        if rest[length..].starts_with(';') {
            length += 1;
        }
        match entity(&rest[..length]) {
            Some(chars) if !rest[length..].starts_with('=') || rest[..length].ends_with(';') => {
                out += chars;
                rest = &rest[length..];
            }
            _ => out.push('&'),
        }
    }
    out + rest
}

/// Bare words in small letters with one space between them, to search and compare titles.
pub fn plain(text: &str) -> String {
    let lower: String = text.nfkd().flat_map(char::to_lowercase).filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    lower.split(|c| !is_letter(c)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}
