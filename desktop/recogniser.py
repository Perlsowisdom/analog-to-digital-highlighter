"""The text recognition on a computer, with ONNX Runtime."""

from pathlib import Path

import numpy as np
import onnxruntime


class Recogniser:
    def __init__(self, path: Path):
        self.session = onnxruntime.InferenceSession(str(path), providers=["CPUExecutionProvider"])
        alphabet = self.session.get_modelmeta().custom_metadata_map["character"]
        self.letters = ["", *alphabet.splitlines(), " "]
        self.name = self.session.get_inputs()[0].name

    def run(self, picture: np.ndarray):
        steps = self.session.run(None, {self.name: picture})[0][0]
        return steps.argmax(1), steps.max(1)
