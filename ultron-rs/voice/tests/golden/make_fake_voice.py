r"""A stand-in Piper voice for the tests: same inputs and outputs as a real one; its "sound" is the ids it got,
then the 3 scales and the length.

    python ultron-rs/voice/tests/golden/make_fake_voice.py ultron-rs/voice/tests/fake-voice.onnx   (onnx needed)
"""
import json, sys
import onnx
from onnx import TensorProto, helper as h
dst = sys.argv[1]
inp = h.make_tensor_value_info("input", TensorProto.INT64, [1, None])
lens = h.make_tensor_value_info("input_lengths", TensorProto.INT64, [1])
scales = h.make_tensor_value_info("scales", TensorProto.FLOAT, [3])
out = h.make_tensor_value_info("output", TensorProto.FLOAT, [1, 1, None])
nodes = [
    h.make_node("Cast", ["input"], ["f"], to=TensorProto.FLOAT),
    h.make_node("Constant", [], ["shape"], value=h.make_tensor("s", TensorProto.INT64, [1], [-1])),
    h.make_node("Reshape", ["f", "shape"], ["flat"]),
    h.make_node("Cast", ["input_lengths"], ["lf"], to=TensorProto.FLOAT),
    h.make_node("Concat", ["flat", "scales", "lf"], ["all"], axis=0),
    h.make_node("Constant", [], ["shape3"], value=h.make_tensor("s3", TensorProto.INT64, [3], [1, 1, -1])),
    h.make_node("Reshape", ["all", "shape3"], ["output"]),
]
g = h.make_graph(nodes, "fake_piper", [inp, lens, scales], [out])
m = h.make_model(g, opset_imports=[h.make_opsetid("", 13)])
m.ir_version = 8
onnx.checker.check_model(m)
onnx.save(m, dst)
cfg = {"audio": {"sample_rate": 22050}, "espeak": {"voice": "en-gb-x-rp"}, "num_speakers": 1, "phoneme_type": "espeak",
       "phoneme_id_map": {"_": [0], "^": [1], "$": [2], " ": [3], ",": [8], ".": [10], "?": [13], "!": [4],
                          **{c: [20 + i] for i, c in enumerate("abdefhiklmnoprstuvwzæðŋɐɑɒɔəɛɜɡɪɹʃʊʌʒθˈˌː")}}}
json.dump(cfg, open(dst + ".json", "w"), ensure_ascii=False)
print("ok", dst)
