"""Reads XHTML and HTML into elements, with Python's own parsers, so that it runs the same everywhere.

Comments and processing instructions stay in the tree, because places in an EPUB are counted
around them. Their tag is not a string.
"""

from __future__ import annotations

import re
from html.parser import HTMLParser
from xml.etree import ElementTree as ET

_VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
# Opening one of these ends an open one of the same group.
_ENDS = {"p": {"p"}, "li": {"li"}, "dt": {"dt", "dd"}, "dd": {"dt", "dd"}, "tr": {"tr", "td", "th"},
         "td": {"td", "th"}, "th": {"td", "th"}, "option": {"option"}}
_KEEPS = {"li": {"ul", "ol"}, "dt": {"dl"}, "dd": {"dl"}, "tr": {"table"}, "td": {"table"}, "th": {"table"}}
_ENDS_P = {"p", "div", "ul", "ol", "dl", "table", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "section",
           "article", "aside", "header", "footer", "figure", "pre", "hr", "nav", "main"}


def name(el) -> str:
    """An element's name without its namespace, '' for a comment."""
    return el.tag.rpartition("}")[2].lower() if isinstance(el.tag, str) else ""


def parse_xml(data: bytes):
    """The root element. Broken XHTML is read the forgiving way."""
    try:
        parser = ET.XMLParser(target=ET.TreeBuilder(insert_comments=True, insert_pis=True))
        parser.feed(data)
        return parser.close()
    except ET.ParseError:
        return parse_html(_decode(data))


def _decode(data: bytes) -> str:
    if data[:2] in (b"\xff\xfe", b"\xfe\xff"):
        return data.decode("utf-16", "replace")
    said = re.search(rb"<\?xml[^>]*encoding=[\"']([\w.-]+)", data[:200]) or re.search(rb"charset=[\"']?([\w.-]+)", data[:2000])
    try:
        return data.decode(said.group(1).decode() if said else "utf-8-sig")
    except (LookupError, UnicodeDecodeError):
        return data.decode("utf-8", "replace")


class _Forgiving(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.top = ET.Element("top")
        self.open = [self.top]

    def handle_starttag(self, tag, attrs, closed=False):
        if tag in _ENDS_P:
            self._end({"p"}, {"td", "th", "li", "div", "section", "body"})
        if tag in _ENDS:
            self._end(_ENDS[tag], _KEEPS.get(tag, set()))
        el = ET.SubElement(self.open[-1], tag, {k: v or "" for k, v in attrs})
        if not closed and tag not in _VOID:
            self.open.append(el)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs, closed=True)

    def _end(self, which, stop):
        for i in range(len(self.open) - 1, 0, -1):
            here = name(self.open[i])
            if here in stop and here not in which:
                return
            if here in which:
                del self.open[i:]
                return

    def handle_endtag(self, tag):
        for i in range(len(self.open) - 1, 0, -1):
            if name(self.open[i]) == tag:
                del self.open[i:]
                return

    def handle_data(self, text):
        el = self.open[-1]
        if len(el):
            el[-1].tail = (el[-1].tail or "") + text
        else:
            el.text = (el.text or "") + text

    def handle_comment(self, text):
        self.open[-1].append(ET.Comment(text))

    def handle_pi(self, text):
        self.open[-1].append(ET.ProcessingInstruction(text))


def parse_html(source: str):
    """The root element, always with a body."""
    parser = _Forgiving()
    parser.feed(source.replace("\r\n", "\n").replace("\r", "\n"))
    parser.close()
    top = parser.top
    for el in top:
        if name(el) in ("package", "ncx", "container") or any(name(child) == "body" for child in el):
            return el
    body = next((el for el in top.iter() if name(el) == "body"), None)
    if body is None:
        body = top
        body.tag = "body"
    root = ET.Element("html")
    root.append(body)
    return root

