# Analog to Digital Highlighter

Scan a line in a paper book with a scanning pen, and the same words are highlighted in your ebook: in Zotero, Readwise, BookFusion and calibre.

The app connects to a Scanmarker Air itself and reads its scans on your own device. It also takes the text of [other pens](#pens). It works on Windows and Android.

## Get it

Download the newest version from the [releases page](https://github.com/Perlsowisdom/analog-to-digital-highlighter/releases): the `Setup.exe` for Windows, or the `.apk` for Android 8 or later. The app tells you when there is a new version.

## Use

1. Open the app and choose the book: from Zotero, BookFusion, calibre (on Windows), or a file (EPUB or PDF).
2. Under **Settings**, choose your kind of pen. The next two steps are for a Scanmarker Air.
3. Turn the pen on, close Scanmarker's own app everywhere, and press **Connect pen**. The pen talks to one device at a time. After the first time, the app connects by itself when it opens. Once the pen reports its battery, the level shows next to "Pen connected" and under **Settings**.
4. Under **Settings**, choose the hand you scan with. Left goes from right to left, right goes from left to right.
5. Scan line by line. Each highlight shows up as a card, and lines that follow each other in the book become one highlight.
6. A card marked **In 3 places**, **Rough match** or **Not found** needs a look from you. The rest is ready.
7. Press **Send** and choose the apps. The app remembers your choice for each book.

You can add a note to a highlight before or after it is sent. A note added later goes to the same apps.

To have highlights sent by themselves, turn on **Send automatically** under **Settings**. A highlight is then sent 15 seconds after your last scan if the app is certain of its place: nearly all letters are right, the beginning and end are, and no other place in the book is like it. The others still wait for **Send**.

A highlight uses the ebook's own words, so misread letters don't end up in your notes. Sending twice doesn't add it twice.

### Pens

Choose yours under **Settings**, **Kind of pen**.

| Kind of pen | For | How it works |
| --- | --- | --- |
| **Scanmarker Air** | The newer kind of Scanmarker Air | The app connects to the pen over Bluetooth. |
| **Pen that types** | Pens that type what they scan at the cursor, such as the C-Pen ReaderPen, LingoPen and DictionaryPen in their keyboard mode, or a C-Pen Connect through C-Pen's own app | Keep the app in front and scan. A line ends with Enter, or when nothing comes for a second. |
| **Pen that saves files** | Pens that save scans as `.txt`, such as the C-Pen ReaderPen (Scan to File), Scanmarker Pro and Pal, and IRISPen Reader 8 | Connect the pen with its cable and open its text file in the app. Opening the same file again adds only what is new, as long as the app stays open. |

Only the Scanmarker Air's scans have been tested with recordings of a real pen. The other two ways follow what the makers' manuals say. Pens that write in ink, and pens whose text stays in their own app, don't work.

### Connecting the apps

- **Zotero on Windows:** needs Zotero 10 or later, open on the same computer. Zotero asks for permission the first time: choose "Always Allow".
- **Zotero on Android:** goes through your library on zotero.org, with a key you make there. The book's file has to be in Zotero's online storage. Highlights show up in Zotero elsewhere after it syncs.
- **Readwise:** paste the token from [readwise.io/access_token](https://readwise.io/access_token).
- **BookFusion:** press Connect and enter the code at bookfusion.com/device. BookFusion shows the app as "KOReader", because this uses the same connection as BookFusion's KOReader plugin.
- **calibre:** on Windows only, with calibre installed on the same computer. There is nothing to connect. The highlights show up in calibre's own ebook viewer the next time you open the book there. calibre itself can be open or closed.

### Limits

- Books with DRM and PDFs that are only page images can't be read. Run text recognition on image PDFs first.
- BookFusion and calibre highlights work for EPUBs, not PDFs.
- The older kind of Scanmarker Air sends its pictures differently, so the app can't read them.

## Privacy

Scans are read on your device. Only the highlights that are sent, by you or automatically, and requests for your own books, go to Zotero, Readwise and BookFusion. When it opens, the app also asks GitHub for the number of the newest version. Sign-ins are kept in Windows Credential Manager, or encrypted with Android's key store. On Android, the app's page is served to the device itself only, and only to the app's own window. On Windows, the app draws its window itself, without Microsoft Edge or another browser.

## The code

| Folder | What it is |
| --- | --- |
| `core` | What Windows and Android share, in Rust: `jbig.rs` unpacks the pen's pictures, `reader.rs` turns them into words, `matcher.rs` finds the words in the book, `zotero.rs`, `readwise.rs` and `bookfusion.rs` talk to those services, `calibre.rs` runs `calibre.py` inside calibre, `app.rs` joins it all, and `page.html` is what you see on Android. |
| `desktop` | The Windows app and its installer. `window.rs` draws the same screens as `page.html`, with [egui](https://github.com/emilk/egui). A change to one belongs in the other. |
| `android` | The Android app: its Java part, and `native`, which joins it to the shared part. |
| `core/tests`, `tests` | Tests. They use stand-ins for the online services. |
| `tools` | Python scripts that fetch the ready-made parts for a build. |

Building needs [Rust](https://rustup.rs), Python 3.13 and `pip install onnx==1.24.0`.

Build the Windows installer with `python desktop/build.py`. It needs [NSIS](https://nsis.sourceforge.io), and works on Windows and Linux. On Linux it also needs mingw-w64 and `rustup target add x86_64-pc-windows-gnu`.

Build the Android app with `rustup target add aarch64-linux-android`, then `gradle assembleRelease` in `android`. It needs JDK 17 or later, and the Android SDK and NDK. To sign it, set `ADH_KEYSTORE` and `ADH_KEYSTORE_PASSWORD`.

To release a version, change the version in `Cargo.toml` and run the [Build and test](https://github.com/Perlsowisdom/analog-to-digital-highlighter/actions/workflows/build.yml) workflow with Publish ticked, or push a tag with the same number, such as `v1.2.3`. GitHub then builds, tests, signs and publishes it.

Run the tests with `python tools/get_model.py`, `python tools/get_parts.py linux` (or `windows`), and `cargo test --release -p highlighter -p analog-to-digital-highlighter`. With calibre installed, `python tests/calibre.py PROGRAM` tests that part with a library of its own.

This project isn't connected with Scanmarker, Zotero, Readwise, BookFusion or calibre. See the [privacy policy](PRIVACY.md), and [THIRD-PARTY.md](THIRD-PARTY.md) for the software it includes.
