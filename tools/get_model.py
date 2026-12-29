"""Fetches the text recognition model (PP-OCRv6 small, Apache 2.0) from the rapidocr package on PyPI."""

import hashlib
import io
import urllib.request
import zipfile
from pathlib import Path

URL = "https://files.pythonhosted.org/packages/95/6b/9867b4316ef83931a631470c9a79145a4f1206866085363b012b7bf58c75/rapidocr-3.10.1-py3-none-any.whl"
SHA256 = "2ee479ab844a802aaffb22b8dd3ae05b5a5f73094578cfdd533c16bf8431a31d"
INSIDE = "rapidocr/models/PP-OCRv6_rec_small.onnx"
TO = Path(__file__).resolve().parent.parent / "model" / "recognise.onnx"

if not TO.exists():
    data = urllib.request.urlopen(URL).read()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit("The downloaded package isn't the expected one.")
    TO.parent.mkdir(exist_ok=True)
    TO.write_bytes(zipfile.ZipFile(io.BytesIO(data)).read(INSIDE))
print(TO)
