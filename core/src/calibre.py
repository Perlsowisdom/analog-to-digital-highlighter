"""The app's part that runs inside calibre: calibre-debug -e calibre.py -- FILE

FILE says what to do, as JSON, and gets the answer. calibre's own code lists the books, takes the book
apart as its viewer does and keeps the highlights, so they end up where the viewer looks for them.
"""

import json
import os
import re
import sys
import traceback
import unicodedata
from collections import Counter, defaultdict
from datetime import datetime, timezone


def libraries():
    from calibre.utils.config import JSONConfig, prefs
    paths = [prefs['library_path'], *(JSONConfig('gui').get('library_usage_stats') or {})]
    seen = {}
    for path in filter(None, paths):
        path = os.path.abspath(path)
        if os.path.exists(os.path.join(path, 'metadata.db')):
            seen.setdefault(os.path.normcase(path), path)
    return list(seen.values())


def books(ask):
    import apsw
    out = []
    for library in libraries():
        db = apsw.Connection(os.path.join(library, 'metadata.db'), flags=apsw.SQLITE_OPEN_READONLY)
        db.setbusytimeout(10000)
        cursor = db.cursor()
        authors = defaultdict(list)
        for book, name in cursor.execute(
                'SELECT l.book, a.name FROM books_authors_link l JOIN authors a ON a.id = l.author ORDER BY l.id'):
            authors[book].append(name.replace('|', ','))
        for book, title, folder, name, kind in cursor.execute(
                'SELECT b.id, b.title, b.path, d.name, d.format FROM books b JOIN data d ON d.book = b.id '
                "WHERE d.format IN ('EPUB', 'PDF')"):
            path = os.path.join(library, *folder.split('/'), f'{name}.{kind.lower()}')
            out.append({'id': path, 'title': title, 'author': ', '.join(authors[book]), 'format': kind})
        db.close()
    return out


def wide(text):
    """How long a text is as JavaScript counts."""
    return len(text) + sum(c > '\uffff' for c in text)


class Page:
    """A chapter as the viewer shows it: without comments, and without some tags that it leaves out."""

    def __init__(self, root):
        from calibre.srv.render_book import anchor_map, ensure_body
        from lxml.etree import iterwalk
        anchor_map(root)                    # the viewer gives named links an id
        ensure_body(root)
        self.root = root
        self.body = next(e for e in root if self.name(e) == 'body')
        self.ids = Counter(root.xpath('//@id'))
        self.runs = []                      # (where it begins, text, the element it is in, the element's own text before it)
        self.size = 0
        self.own = Counter()                # how much text each element has had so far
        skipped = None
        for event, e in iterwalk(self.body, events=('start', 'end', 'comment', 'pi')):
            if skipped is not None:
                if event == 'end' and e is skipped:
                    skipped = None
            elif event == 'start':
                if self.left_out(e):
                    skipped = e
                else:
                    self.add(e.text, e)
            elif e is not self.body:
                self.add(e.tail, e.getparent())
        self.text = ''.join(run[1] for run in self.runs)

    @staticmethod
    def name(e):
        return e.tag.rpartition('}')[2] if isinstance(e.tag, str) else ''

    def left_out(self, e):
        return e.getparent() is self.body and self.name(e) in ('meta', 'base')

    def add(self, text, parent):
        if text:
            self.runs.append((self.size, text, parent, self.own[parent]))
            self.size += len(text)
            self.own[parent] += wide(text)

    def find(self, words, near):
        """Where the words begin and end, the nearest if they are there more than once."""
        for form in (words, unicodedata.normalize('NFC', words)):       # calibre joins accents to letters in some books
            places = [m.start() for m in re.finditer(f'(?={re.escape(form)})', self.text)]
            if form and places:
                at = min(places, key=lambda at: abs(at - near))
                return at, at + len(form)
        return None

    def step(self, e):
        before = sum(1 for x in e.itersiblings(preceding=True) if self.name(x) and not self.left_out(x))
        number = 4 if e is self.body else 2 * (before + 1)
        name = e.get('id')
        if not name or self.ids[name] > 1:
            return f'/{number}'
        return f'/{number}[' + re.sub(r'[\[\],^();~@!]', r'^\g<0>', name) + ']'

    def cfi(self, at, end):
        """A place the way the viewer writes it. end: the place is behind a letter, not before one."""
        begin, text, parent, before = next(r for r in reversed(self.runs) if r[0] + end <= at)
        # The viewer counts all of the element's own text, from its first child on.
        first = '/1'
        if not parent.text:
            for e in parent:
                if self.name(e):
                    if not self.left_out(e):
                        first = self.step(e)
                        break
                elif e.tail:
                    break
        path = ''
        e = parent
        while e is not None:
            path = self.step(e) + path
            e = e.getparent()
        return f'{path}{first}:{before + wide(text[:at - begin])}'


def send(ask):
    from calibre.ebooks.oeb.iterator.book import extract_book
    from calibre.gui2.viewer.integration import (
        get_book_library_details, load_annotations_map_from_library, save_annotations_list_to_library)
    from calibre.ptempfile import TemporaryDirectory
    from calibre.srv.render_book import SimpleContainer
    from calibre.utils.logging import default_log
    from calibre.utils.short_uuid import uuid4

    details = get_book_library_details(ask['id'])
    if details is None or not os.path.exists(ask['id']):
        return {'gone': True}

    def kept():
        return [h for h in load_annotations_map_from_library(details).get('highlight', ()) if not h.get('removed')]

    place = lambda h: (h.get('spine_name'), h.get('start_cfi'), h.get('end_cfi'))
    there = {place(h): h for h in kept()}
    rows, new, pages = [], [], {}
    with TemporaryDirectory('_highlighter') as folder:
        opf = extract_book(ask['id'], folder, log=default_log, only_input_plugin=True)[1]
        container = SimpleContainer(folder, opf, default_log)
        spine = [name for name, linear in container.spine_names]
        for item in ask['items']:
            name = item['file']
            if name in spine and name not in pages:
                pages[name] = Page(container.parsed(name))
            page = pages.get(name)
            found = page and page.find(item['exact'], item['start'])
            if not found:
                rows.append('lost')
                continue
            now = datetime.now(timezone.utc)
            highlight = {
                'type': 'highlight', 'uuid': uuid4(), 'highlighted_text': item['quote'],
                'timestamp': now.isoformat(timespec='milliseconds').replace('+00:00', 'Z'),
                'start_cfi': page.cfi(found[0], 0), 'end_cfi': page.cfi(found[1], 1),
                'style': {'kind': 'color', 'type': 'builtin', 'which': 'yellow'},
                'spine_name': name, 'spine_index': spine.index(name),
            }
            if item['note']:
                highlight['notes'] = item['note']
            if item['chapter']:
                highlight['toc_family_titles'] = [item['chapter']]
            old = there.get(place(highlight))
            if old:
                note, had = item['note'], old.get('notes') or ''
                if item.get('was') is None or had == note:
                    rows.append('already')
                    continue
                if had and had != item['was']:          # what was written in calibre itself stays
                    note = had if note in had else f'{had}\n{note}'
                highlight = dict(old, notes=note, timestamp=highlight['timestamp'])
                if not note:
                    del highlight['notes']
            there[place(highlight)] = highlight
            rows.append((highlight, 'noted' if old else 'sent'))
            new.append((highlight, now.timestamp()))
        container = None
    if new:
        save_annotations_list_to_library(details, new)
        notes = {h['uuid']: h.get('notes') for h in kept()}
        done = lambda h: h['uuid'] in notes and notes[h['uuid']] == h.get('notes')
        rows = [row if isinstance(row, str) else row[1] if done(row[0]) else 'failed' for row in rows]
    return {'rows': rows}


if __name__ == '__main__':
    with open(sys.argv[1], encoding='utf-8') as f:
        ask = json.load(f)
    try:
        answer = {'books': books, 'send': send}[ask['do']](ask)
    except Exception as e:
        answer = {'error': f'{type(e).__name__}: {e}', 'more': traceback.format_exc()}
    with open(sys.argv[1], 'w', encoding='utf-8') as f:
        json.dump(answer, f)
