"""Fetches the text recognition model (PP-OCRv6 small, Apache 2.0) from the rapidocr package on PyPI,
and stores its weights as 16-bit numbers. That halves the file, and it reads the same. Needs: pip install onnx==1.24.0"""

import hashlib
import io
import urllib.request
import zipfile
from pathlib import Path

URL = "https://files.pythonhosted.org/packages/95/6b/9867b4316ef83931a631470c9a79145a4f1206866085363b012b7bf58c75/rapidocr-3.10.1-py3-none-any.whl"
SHA256 = "2ee479ab844a802aaffb22b8dd3ae05b5a5f73094578cfdd533c16bf8431a31d"
INSIDE = "rapidocr/models/PP-OCRv6_rec_small.onnx"
TO = Path(__file__).resolve().parent.parent / "model" / "recognise.onnx"



def smaller(data: bytes) -> bytes:
    import numpy as np
    import onnx
    from onnx import TensorProto, helper, numpy_helper

    model = onnx.load_from_string(data)
    graph = model.graph
    casts = []

    def halve(tensor, name):
        """Stores the weights under another name, and turns them back into 32 bits when the model loads."""
        half = numpy_helper.to_array(tensor).astype(np.float16)
        if not np.isfinite(half).all():
            raise SystemExit("These weights don't fit in 16 bits.")
        tensor.CopyFrom(numpy_helper.from_array(half, name + "_half"))
        casts.append(helper.make_node("Cast", [name + "_half"], [name], to=TensorProto.FLOAT))

    def large(tensor):
        return tensor.data_type == TensorProto.FLOAT and np.prod(tensor.dims) >= 256

    for tensor in graph.initializer:
        if large(tensor):
            halve(tensor, tensor.name)
    constants = [node for node in graph.node if node.op_type == "Constant"]
    others = [node for node in graph.node if node.op_type != "Constant"]
    for node in constants:
        if node.attribute[0].name == "value" and large(node.attribute[0].t):
            halve(node.attribute[0].t, node.output[0])
            node.output[0] += "_half"
    del graph.node[:]
    graph.node.extend(constants + casts + others)
    onnx.checker.check_model(model)
    return model.SerializeToString(deterministic=True)


if not TO.exists():
    data = urllib.request.urlopen(URL).read()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit("The downloaded package isn't the expected one.")
    TO.parent.mkdir(exist_ok=True)
    TO.write_bytes(smaller(zipfile.ZipFile(io.BytesIO(data)).read(INSIDE)))
print(TO)
