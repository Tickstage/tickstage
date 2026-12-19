#!/usr/bin/env python3
import base64
import json
import struct
import sys
import zlib


def png(w, h, px):
    raw = b"".join(b"\0" + bytes(c for x in range(w) for c in px(x, y)) for y in range(h))

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def tex(i, name, w, h, px, **extra):
    t = {
        "id": str(i),
        "name": name,
        "uuid": f"00000000-0000-4000-8000-0000000000{i:02d}",
        "width": w,
        "height": h,
        "uv_width": 16,
        "uv_height": 16,
        "render_mode": "default",
        "render_sides": "auto",
        "frame_time": 1,
        "frame_interpolate": False,
        "source": "data:image/png;base64," + base64.b64encode(png(w, h, px)).decode(),
    }
    t.update(extra)
    return t


def solid(c):
    return lambda x, y: c


textures = [
    tex(0, "opaque.png", 4, 4, solid((230, 60, 40, 255))),
    tex(1, "cutout.png", 4, 4, lambda x, y: (240, 220, 40, 255) if x < 2 else (0, 0, 0, 0)),
    tex(2, "translucent.png", 4, 4, solid((40, 120, 240, 128))),
    tex(3, "additive.png", 4, 4, solid((40, 200, 60, 255)), render_mode="additive"),
    tex(4, "sequence.png", 4, 8, lambda x, y: (220, 40, 220, 255) if y < 4 else (40, 220, 220, 255), frame_time=5),
    tex(5, "double.png", 4, 4, solid((235, 235, 235, 255)), render_sides="double"),
    tex(6, "asym.png", 4, 4, lambda x, y: (240, 220, 40, 255) if x < 2 else (40, 200, 60, 255)),
    tex(7, "scroll.png", 4, 4, lambda x, y: (230, 40, 40, 255) if x < 2 else (40, 60, 230, 255)),
    tex(8, "glass.png", 4, 4, solid((240, 200, 60, 128)), render_sides="double"),
]

SLOT = [0, 0, 1, 2, 3, 4, 5, 6, 7, 8]


def uid(i):
    return f"10000000-0000-4000-8000-0000000000{i:02d}"


def x0(i):
    return -36 + 8 * i


elements = []
for i, t in enumerate(SLOT):
    a, b = x0(i), x0(i) + 6
    if i == 1:
        elements.append({
            "type": "mesh", "name": "mesh_face", "uuid": uid(i), "origin": [0, 0, 0], "rotation": [0, 0, 0],
            "vertices": {"a": [a, 0, 0], "b": [b, 0, 0], "c": [b, 6, 0], "d": [a, 6, 0]},
            "faces": {"f": {"texture": t, "vertices": ["a", "b", "c", "d"],
                            "uv": {"a": [0, 16], "b": [16, 16], "c": [16, 0], "d": [0, 0]}}},
        })
    else:
        elements.append({
            "type": "cube", "name": f"face_{i}", "uuid": uid(i), "from": [a, 0, 0], "to": [b, 6, 0],
            "origin": [0, 0, 0], "rotation": [0, 0, 0], "inflate": 0,
            "faces": {"south": {"texture": t, "uv": [0, 0, 16, 16]}},
        })

MIRROR = "20000000-0000-4000-8000-000000000001"
SCROLL = "20000000-0000-4000-8000-000000000002"
outliner = [uid(i) for i in range(7)] + [uid(9)] + [
    {"name": "mirror", "uuid": MIRROR, "origin": [x0(7) + 3, 3, 0], "rotation": [0, 0, 0], "children": [uid(7)]},
    {"name": "scroll", "uuid": SCROLL, "origin": [x0(8) + 3, 3, 0], "rotation": [0, 0, 0], "children": [uid(8)]},
]


def key(channel, time, x, y=0, z=0):
    return {"channel": channel, "time": time, "interpolation": "linear", "data_points": [{"x": x, "y": y, "z": z}]}


animations = [{
    "name": "show", "uuid": "30000000-0000-4000-8000-000000000001", "loop": "loop", "length": 1.0,
    "animators": {
        MIRROR: {"name": "mirror", "type": "bone", "keyframes": [key("scale", 0.0, -1, 1, 1)]},
        SCROLL: {"name": "scroll", "type": "bone",
                 "keyframes": [key("uv_offset", 0.0, 0), key("uv_offset", 1.0, 16)]},
    },
}]

model = {
    "meta": {"format_version": "4.10", "model_format": "free", "box_uv": False},
    "name": "model_sides",
    "resolution": {"width": 16, "height": 16},
    "textures": textures,
    "elements": elements,
    "outliner": outliner,
    "animations": animations,
}
json.dump(model, sys.stdout, indent=1, sort_keys=True)
sys.stdout.write("\n")
