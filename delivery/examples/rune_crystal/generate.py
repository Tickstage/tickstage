#!/usr/bin/env python3
"""生成示例「符文水晶」的原创贴图、模型与交付源文件（确定性输出，仅用标准库）。

用法：python3 -I generate.py   （在任意目录运行，输出写到本脚本所在目录）
"""
import json
import math
import struct
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent


def png(path, w, h, pixel):
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            raw.extend(max(0, min(255, int(round(c)))) for c in pixel(x, y))

    def chunk(kind, data):
        c = kind + data
        return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c) & 0xFFFFFFFF)

    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
    data += chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    path.write_bytes(data)


def rune_disc(color, glow):
    """64×64 透明底的符文法阵：三道同心环、12 条放射刻线、6 个方形符印。"""
    n = 64

    def px(x, y):
        cx, cy = x + 0.5 - n / 2, y + 0.5 - n / 2
        r = math.hypot(cx, cy) / (n / 2)
        a = math.atan2(cy, cx)
        on = 0.0
        for ring, width in ((0.94, 0.035), (0.78, 0.025), (0.42, 0.03)):
            on = max(on, 1.0 - abs(r - ring) / width)
        sector = (a / (2 * math.pi) * 12) % 1.0
        if 0.48 < r < 0.74 and abs(sector - 0.5) < 0.06:
            on = max(on, 0.9)
        for k in range(6):
            ga = k * math.pi / 3 + math.pi / 6
            gx, gy = math.cos(ga) * 0.6 * n / 2, math.sin(ga) * 0.6 * n / 2
            if abs(cx - gx) < 2.2 and abs(cy - gy) < 2.2 and not (abs(cx - gx) < 1.0 and abs(cy - gy) < 1.0):
                on = max(on, 1.0)
        if r < 0.12:
            on = max(on, 0.8)
        on = max(0.0, min(1.0, on))
        if on <= 0.05:
            haze = glow * max(0.0, 1.0 - r) * 0.35 if r < 1.0 else 0.0
            return (*color, 255 * haze)
        return (*[c + (255 - c) * on * glow for c in color], 255 * (0.55 + 0.45 * on))

    return px


def crystal(base, tip, veins, cracks=False):
    def px(x, y):
        t = y / 15
        c = [b + (tp - b) * (1 - t) for b, tp in zip(base, tip)]
        if (x + y) % 7 == 0 or (x - y) % 9 == 0:
            c = [v + (w - v) * 0.6 for v, w in zip(c, veins)]
        if x in (0, 15):
            c = [v * 0.7 for v in c]
        if cracks and ((x * 3 + y * 5) % 11 == 0 or (abs(x - 8) == abs(y - 7) and y < 12)):
            c = [30, 20, 45]
        return (*c, 235)

    return px


def write_textures():
    t = HERE / "textures"
    png(t / "disc_dormant.png", 64, 64, rune_disc((96, 70, 190), 0.25))
    png(t / "disc_awakened.png", 64, 64, rune_disc((90, 210, 255), 0.85))
    png(t / "crystal_dormant.png", 16, 16, crystal((40, 30, 110), (110, 90, 200), (150, 140, 240)))
    png(t / "crystal_awakened.png", 16, 16, crystal((60, 170, 230), (200, 250, 255), (255, 255, 255)))
    png(t / "crystal_fractured.png", 16, 16, crystal((60, 150, 210), (180, 235, 255), (240, 250, 255), cracks=True))
    png(t / "shard.png", 16, 16, crystal((120, 220, 255), (230, 255, 255), (255, 255, 255)))


def faces(tex, uv=(0, 0, 16, 16)):
    return {d: {"uv": list(uv), "texture": tex} for d in ("north", "south", "east", "west", "up", "down")}


def write_models():
    m = HERE / "models"
    disc = {
        "textures": {"rune": "textures/disc_dormant.png", "particle": "#rune"},
        "elements": [
            {"from": [0, 7.9, 0], "to": [16, 8.1, 16],
             "faces": {"up": {"uv": [0, 0, 16, 16], "texture": "#rune"},
                       "down": {"uv": [0, 16, 16, 0], "texture": "#rune"}}}
        ],
    }
    rot = {"origin": [8, 8, 8], "axis": "y", "angle": 45}
    crys = {
        "textures": {"body": "textures/crystal_dormant.png", "particle": "#body"},
        "elements": [
            {"from": [6, 3, 6], "to": [10, 13, 10], "rotation": rot, "faces": faces("#body", (6, 0, 10, 16))},
            {"from": [6.75, 0, 6.75], "to": [9.25, 3, 9.25], "rotation": rot, "faces": faces("#body", (6, 12, 10, 16))},
            {"from": [6.75, 13, 6.75], "to": [9.25, 16, 9.25], "rotation": rot, "faces": faces("#body", (6, 0, 10, 4))},
            {"from": [7, 4.5, 4.5], "to": [9, 11.5, 11.5], "faces": faces("#body", (4, 2, 12, 14))},
            {"from": [4.5, 4.5, 7], "to": [11.5, 11.5, 9], "faces": faces("#body", (4, 2, 12, 14))},
        ],
    }
    shard = {
        "textures": {"body": "textures/shard.png", "particle": "#body"},
        "elements": [
            {"from": [7, 4, 7], "to": [9, 12, 9], "rotation": {"origin": [8, 8, 8], "axis": "z", "angle": 22.5},
             "faces": faces("#body", (7, 0, 9, 16))},
            {"from": [7.5, 3, 7.5], "to": [8.5, 13, 8.5], "rotation": {"origin": [8, 8, 8], "axis": "x", "angle": -22.5},
             "faces": faces("#body", (7, 0, 9, 16))},
        ],
    }
    for name, data in (("rune_disc", disc), ("crystal", crys), ("shard", shard)):
        (m / f"{name}.json").write_text(json.dumps(data, indent=2) + "\n")


def r3(v):
    return [round(x, 4) for x in v]


def write_source():
    entities = [
        {
            "id": "disc", "model": "disc_dormant", "spawnTick": 0, "despawnTick": 100, "brightness": 15, "viewRange": 1.5,
            "keyframes": [
                {"tick": 0, "translation": [0, 0.03, 0], "scale": [0.2, 1, 0.2], "ease": "smooth"},
                {"tick": 12, "translation": [0, 0.03, 0], "scale": [4, 1, 4]},
                {"tick": 88, "translation": [0, 0.03, 0], "rotation": [0, 240, 0], "scale": [4, 1, 4], "ease": "smooth"},
                {"tick": 100, "translation": [0, 0.03, 0], "rotation": [0, 270, 0], "scale": [0.1, 1, 0.1]},
            ],
            "modelSwaps": [{"tick": 40, "model": "disc_awakened"}],
        },
        {
            "id": "crystal", "model": "crystal_dormant", "spawnTick": 4, "despawnTick": 96, "brightness": 15,
            "keyframes": [
                {"tick": 4, "translation": [0, 0.3, 0], "scale": [0.2, 0.2, 0.2], "ease": "smooth"},
                {"tick": 28, "translation": [0, 1.6, 0], "scale": [1, 1.4, 1]},
                {"tick": 40, "translation": [0, 1.8, 0], "rotation": [0, 90, 0], "scale": [1.1, 1.5, 1.1]},
                {"tick": 76, "translation": [0, 1.8, 0], "rotation": [0, 630, 0], "scale": [1.1, 1.5, 1.1], "ease": "step"},
                {"tick": 78, "translation": [0, 1.7, 0], "rotation": [0, 630, 10], "scale": [1.3, 1.3, 1.3]},
                {"tick": 96, "translation": [0, 0.4, 0], "rotation": [0, 720, 30], "scale": [0.05, 0.05, 0.05]},
            ],
            "modelSwaps": [{"tick": 40, "model": "crystal_awakened"}, {"tick": 78, "model": "crystal_fractured"}],
        },
    ]
    for i in range(3):
        keys = []
        for k, tick in enumerate(range(40, 91, 5)):
            a = math.radians(i * 120 + (tick - 40) * 9)
            radius = 1.4 if tick < 78 else 1.4 + (tick - 78) * 0.12
            keys.append({"tick": tick, "translation": r3([radius * math.cos(a), 1.8 + 0.25 * math.sin(a * 2), -radius * math.sin(a)]),
                         "rotation": [0, round((tick - 40) * 9 + i * 120, 3), 25], "scale": [0.6, 0.6, 0.6]})
        entities.append({"id": f"shard_{'abc'[i]}", "model": "shard", "spawnTick": 40, "despawnTick": 90,
                         "brightness": 15, "keyframes": keys})
    src = {
        "format": "studio-fx-source",
        "formatVersion": 1,
        "id": "rune_crystal",
        "version": "1.0.0",
        "namespace": "studiofx",
        "title": "符文水晶（示例）",
        "durationTicks": 100,
        "timeoutTicks": 160,
        "anchor": {"mode": "caster", "followYaw": True},
        "models": [
            {"id": "disc_dormant", "model": "models/rune_disc.json"},
            {"id": "disc_awakened", "model": "models/rune_disc.json", "textures": {"rune": "textures/disc_awakened.png"}},
            {"id": "crystal_dormant", "model": "models/crystal.json"},
            {"id": "crystal_awakened", "model": "models/crystal.json", "textures": {"body": "textures/crystal_awakened.png"}},
            {"id": "crystal_fractured", "model": "models/crystal.json", "textures": {"body": "textures/crystal_fractured.png"}},
            {"id": "shard", "model": "models/shard.json"},
        ],
        "entities": entities,
        "particles": [
            {"pattern": "ring", "start": 2, "end": 40, "every": 3, "offset": [0, 0.1, 0], "radius": 1.8, "points": 18,
             "spin": 0.3, "particle": "minecraft:dust", "color": [0.45, 0.3, 0.9], "size": 0.8},
            {"pattern": "point", "start": 6, "end": 38, "every": 2, "entity": "crystal", "particle": "minecraft:enchant",
             "count": 4, "spread": [0.6, 0.4, 0.6], "speed": 0.4},
            {"pattern": "burst", "start": 40, "end": 41, "entity": "crystal", "particle": "minecraft:end_rod",
             "points": 30, "radius": 0.2, "speed": 0.18},
            {"pattern": "point", "start": 40, "end": 41, "entity": "crystal", "particle": "minecraft:flash",
             "color": [0.6, 0.95, 1.0]},
            {"pattern": "ring", "start": 41, "end": 90, "every": 3, "offset": [0, 0.08, 0], "radius": 2.7, "points": 28,
             "spin": -0.4, "particle": "minecraft:dust_color_transition", "color": [0.4, 0.85, 1.0],
             "toColor": [1.0, 1.0, 1.0], "size": 1.1},
            {"pattern": "point", "start": 44, "end": 76, "every": 2, "entity": "crystal", "particle": "minecraft:electric_spark",
             "count": 3, "spread": [0.35, 0.6, 0.35], "speed": 0.05},
            {"pattern": "burst", "start": 78, "end": 79, "entity": "crystal", "particle": "minecraft:dust",
             "points": 40, "radius": 0.6, "color": [0.75, 0.95, 1.0], "size": 1.4},
            {"pattern": "burst", "start": 78, "end": 80, "entity": "crystal", "particle": "minecraft:glow",
             "points": 12, "radius": 0.5, "speed": 0.1},
        ],
        "sounds": [
            {"tick": 0, "sound": "minecraft:block.amethyst_block.resonate", "volume": 1.0, "pitch": 0.8},
            {"tick": 20, "sound": "minecraft:block.amethyst_block.chime", "entity": "crystal", "pitch": 1.2},
            {"tick": 40, "sound": "minecraft:block.beacon.activate", "pitch": 1.5},
            {"tick": 78, "sound": "minecraft:block.amethyst_cluster.break", "entity": "crystal", "volume": 1.2},
            {"tick": 92, "sound": "minecraft:block.beacon.deactivate", "pitch": 1.8, "volume": 0.7},
        ],
        "meta": {"author": "studio delivery example", "license": "CC0-1.0（本示例贴图/模型为程序生成的原创内容）"},
    }
    (HERE / "rune_crystal.fx.json").write_text(json.dumps(src, indent=2, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    write_textures()
    write_models()
    write_source()
    print("ok")
