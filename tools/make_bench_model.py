"""속도 측정용 신경망을 만든다. 학습된 모델이 아니며 YOLO-nano와 비슷한 규모의 연산량만 흉내 낸다.

사용: uv run --with onnx --with numpy tools/make_bench_model.py
가중치를 상수 노드로 넣어 파일이 몇 KB에 그친다.
"""

from pathlib import Path

import numpy as np
from onnx import TensorProto, checker, helper, numpy_helper, save

OUT = Path(__file__).resolve().parent.parent / "assets"


def build(size):
    nodes, inits, count = [], [], 0

    def conv(x, ci, co, k, s):
        nonlocal count
        count += 1
        n = f"c{count}"
        inits.append(numpy_helper.from_array(np.array([co, ci, k, k], np.int64), n + "_shape"))
        value = helper.make_tensor("value", TensorProto.FLOAT, [1], [1.0 / (ci * k * k)])
        nodes.append(helper.make_node("ConstantOfShape", [n + "_shape"], [n + "_w"], value=value))
        nodes.append(helper.make_node("Conv", [x, n + "_w"], [n], kernel_shape=[k, k], strides=[s, s], pads=[k // 2] * 4))
        nodes.append(helper.make_node("Sigmoid", [n], [n + "_s"]))
        nodes.append(helper.make_node("Mul", [n, n + "_s"], [n + "_o"]))
        return n + "_o"

    x, ch = "x", 3
    for out, blocks in ((16, 0), (32, 1), (64, 2), (128, 2), (256, 1)):
        x, ch = conv(x, ch, out, 3, 2), out
        for _ in range(blocks):
            y = conv(conv(x, ch, ch // 2, 3, 1), ch // 2, ch, 3, 1)
            count += 1
            nodes.append(helper.make_node("Add", [x, y], [f"a{count}"]))
            x = f"a{count}"
    x = conv(x, ch, 64, 1, 1)
    grid = size // 32
    graph = helper.make_graph(
        nodes,
        f"bench_{size}",
        [helper.make_tensor_value_info("x", TensorProto.FLOAT, [1, 3, size, size])],
        [helper.make_tensor_value_info(x, TensorProto.FLOAT, [1, 64, grid, grid])],
        inits,
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], ir_version=9)
    checker.check_model(model)
    return model


for size in (640, 416):
    save(build(size), OUT / f"bench_{size}.onnx")
