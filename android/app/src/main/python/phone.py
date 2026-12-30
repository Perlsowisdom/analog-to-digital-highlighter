"""Analog to Digital Highlighter on an Android phone: joins the shared part to Android."""

import threading
from pathlib import Path

import numpy as np
from java import jclass

import app
import pen
import reader

PORT = 8766
the_pen = None
JAVA = "io.github.perlsowisdom.highlighter."
PenLink, JavaRecogniser, Secrets = (jclass(JAVA + name) for name in ("PenLink", "Recogniser", "Secrets"))


class Recogniser:
    def __init__(self, context):
        self.java = JavaRecogniser(context)
        self.letters = ["", *str(self.java.alphabet()).splitlines(), " "]

    def run(self, picture):
        _, _, height, width = picture.shape
        answer = bytes(self.java.run(picture.astype("<f4").tobytes(), height, width))
        steps = np.frombuffer(answer, "<f4").reshape(-1, 2)
        return steps[:, 0].astype(int), steps[:, 1]


class Phone(app.Device):
    kind = "phone"

    def __init__(self, context):
        self.context = context
        self.folder = Path(str(context.getFilesDir().getAbsolutePath())) / "highlighter"
        self.folder.mkdir(exist_ok=True)
        self.secrets = Secrets(context)
        self.store = context.getPackageManager().getInstallerPackageName(context.getPackageName()) == "com.android.vending"

    def link(self, link_pen):
        global the_pen
        the_pen = link_pen
        return PenLink(self.context, link_pen, pen.SERVICE, pen.FROM_PEN, pen.NOT_FOUND.replace("phone and computer", "phone"))

    def secret(self, name):
        value = self.secrets.get(name)
        return str(value) if value is not None else None

    def keep(self, name, value):
        self.secrets.put(name, value)


def open_app(context) -> str:
    phone = Phone(context)
    try:
        server, _, key = app.make_server(phone, PORT)
    except OSError:                     # another app has that port
        server, _, key = app.make_server(phone, 0)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    threading.Thread(target=lambda: reader.use(Recogniser(context)), daemon=True).start()
    return f"http://127.0.0.1:{server.server_address[1]}/?key={key}"
