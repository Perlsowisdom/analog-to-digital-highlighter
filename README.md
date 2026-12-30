# Analog to Digital Highlighter

Scan a line in a paper book with a Scanmarker Air pen, and the same words are highlighted in your ebook: in Zotero, Readwise and BookFusion.

The app connects to the pen itself, reads the scan on your own device and finds the words in the book. It works on Windows and Android.

## Get it

Download the newest version from the [releases page](https://github.com/Perlsowisdom/analog-to-digital-highlighter/releases): the `Setup.exe` for Windows, or the `.apk` for Android 8 or later. The app tells you when there is a new version.

## Use

1. Open the app and choose the book: from Zotero, from BookFusion, or a file (EPUB or PDF).
2. Turn the pen on, close Scanmarker's own app everywhere, and press **Connect pen**. The pen talks to one device at a time. After the first time, the app connects by itself when it opens.
3. Under **Settings**, choose the hand you scan with. Left goes from right to left, right goes from left to right.
4. Scan line by line. Each highlight shows up as a card, and lines that follow each other in the book become one highlight.
5. A card marked **In 3 places**, **Rough match** or **Not found** needs a look from you. The rest is ready.
6. Press **Send** and choose the apps. The app remembers your choice for each book.

A highlight uses the ebook's own words, so misread letters don't end up in your notes. Sending twice doesn't add it twice.

### Connecting the apps

- **Zotero on Windows:** needs Zotero 10 or later, open on the same computer. Zotero asks for permission the first time: choose "Always Allow".
- **Zotero on Android:** goes through your library on zotero.org, with a key you make there. The book's file has to be in Zotero's online storage. Highlights show up in Zotero elsewhere after it syncs.
- **Readwise:** paste the token from [readwise.io/access_token](https://readwise.io/access_token).
- **BookFusion:** press Connect and enter the code at bookfusion.com/device. BookFusion shows the app as "KOReader", because this uses the same connection as BookFusion's KOReader plugin.

### Limits

- Books with DRM and PDFs that are only page images can't be read. Run text recognition on image PDFs first.
- BookFusion highlights work for EPUBs, not PDFs.
- The newer kind of Scanmarker Air is supported. The older kind sends its pictures differently.

## Privacy

Scans are read on your device. Only the highlights you send, and requests for your own books, go to Zotero, Readwise and BookFusion. When it opens, the app also asks GitHub for the number of the newest version. Sign-ins are kept in Windows Credential Manager, or encrypted with Android's key store. The app's page is served to the device itself only, and only to the app's own window.

## The code

| Folder | What it is |
| --- | --- |
| `core` | What Windows and Android share, in Python: `jbig.py` unpacks the pen's pictures, `reader.py` turns them into words, `matcher.py` finds the words in the book, `app.py` talks to Zotero, Readwise and BookFusion, and `page.html` is what you see. |
| `desktop` | The Windows app and its installer. |
| `android` | The Android app. |
| `tests` | Tests. They use stand-ins for the online services. |

Build the Windows installer with `pip install onnx==1.24.0`, then `python desktop/build.py`. It needs [uv](https://docs.astral.sh/uv/) and [NSIS](https://nsis.sourceforge.io), and works on Windows and Linux.

Build the Android app with `pip install onnx==1.24.0`, `python tools/get_model.py`, then `gradle assembleRelease` in `android`. It needs JDK 17 or later, the Android SDK and Python 3.13. To sign it, set `ADH_KEYSTORE` and `ADH_KEYSTORE_PASSWORD`.

To release a version, change `VERSION` in `core/app.py` and run the [Build and test](https://github.com/Perlsowisdom/analog-to-digital-highlighter/actions/workflows/build.yml) workflow with Publish ticked, or push a tag with the same number, such as `v1.2.3`. GitHub then builds, tests, signs and publishes it.

Run the tests with `pip install -r requirements-desktop.txt` and `python -m unittest discover tests`.

This project isn't connected with Scanmarker, Zotero, Readwise or BookFusion. See the [privacy policy](PRIVACY.md), and [THIRD-PARTY.md](THIRD-PARTY.md) for the software it includes.
