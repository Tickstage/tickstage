#!/usr/bin/env python3
"""生成第二个示例「霜灯」的原创贴图、模型与交付源文件（确定性输出，仅用标准库）。

与 rune_crystal 刻意不同，用来证明目标预览不依赖某个具体特效：
- 命名空间 glacierfx、锚点 fixed（不跟随朝向）；
- 半透明冰壳贴图（alpha ≈ 0.45 → Translucent 材质）、镂空笼条、shade:false 灯芯；
- 元素旋转 45° / 22.5° / -22.5°（y 轴与 x 轴）、面 rotation 90；
- parent minecraft:item/generated 的平面精灵（按 layer0 逐像素挤出）；
- 未设 brightness 的实体（取世界光照）；
- 粒子 soul_fire_flame / snowflake / end_rod / dust，声音两条。

用法：python3 -I generate.py   （输出写到本脚本所在目录）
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
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def ice_glass(x, y):
    """半透明冰壳：霜纹略亮略实，其余 alpha ≈ 0.45。"""
    frost = (x * 5 + y * 3) % 13 == 0 or (x - y) % 11 == 0
    edge = x in (0, 15) or y in (0, 15)
    if edge:
        return (200, 235, 255, 210)
    if frost:
        return (225, 245, 255, 150)
    return (150, 205, 240, 115)


def core(lit):
    def px(x, y):
        d = math.hypot(x - 7.5, y - 7.5) / 8
        if lit:
            c = (255, 250 - 60 * d, 200 - 120 * d)
        else:
            c = (70 + 40 * (1 - d), 90 + 50 * (1 - d), 130 + 60 * (1 - d))
        return (*c, 255)

    return px


def cage(x, y):
    """笼条：两列镂空（alpha 0），其余深铁色。"""
    if x in (5, 6, 9, 10):
        return (0, 0, 0, 0)
    shade = 60 + (y % 4) * 8
    return (shade, shade + 10, shade + 25, 255)


def glyph(x, y):
    """雪花符：六臂 + 中心，镂空背景（item/generated 会按非透明像素挤出侧面）。"""
    cx, cy = x - 7.5, y - 7.5
    r = math.hypot(cx, cy)
    a = math.atan2(cy, cx)
    f = (a / (math.pi / 3)) % 1.0
    off_arm = min(f, 1.0 - f) * r  # 到最近一条臂的近似距离（像素）
    on = (r < 7.4 and off_arm < 0.75) or r < 1.6 or (3.2 < r < 4.4 and off_arm < 1.8)
    if not on:
        return (0, 0, 0, 0)
    return (190 + 60 * (1 - r / 8), 235, 255, 255)


def icicle(x, y):
    t = y / 15
    return (170 + 70 * (1 - t), 220 + 30 * (1 - t), 255, 255 if (x + y) % 5 else 200)


def write_textures():
    t = HERE / "textures"
    png(t / "ice_glass.png", 16, 16, ice_glass)
    png(t / "core_dim.png", 16, 16, core(False))
    png(t / "core_lit.png", 16, 16, core(True))
    png(t / "cage.png", 16, 16, cage)
    png(t / "glyph.png", 16, 16, glyph)
    png(t / "icicle.png", 16, 16, icicle)


def faces(tex, uv=(0, 0, 16, 16), rot=None, only=None):
    out = {}
    for d in ("north", "south", "east", "west", "up", "down"):
        if only and d not in only:
            continue
        f = {"uv": list(uv), "texture": tex}
        if rot and d in rot:
            f["rotation"] = rot[d]
        out[d] = f
    return out


def write_models():
    m = HERE / "models"
    m.mkdir(exist_ok=True)
    lantern = {
        "textures": {"glass": "textures/ice_glass.png", "core": "textures/core_dim.png", "cage": "textures/cage.png", "particle": "#glass"},
        "elements": [
            {"from": [6, 3, 6], "to": [10, 11, 10], "shade": False, "faces": faces("#core", (4, 4, 12, 12))},
            {"from": [4, 1, 4], "to": [12, 13, 12], "faces": faces("#glass")},
            # 四根笼条绕 y 转 45°，组成菱形笼
            *[
                {"from": [7, 0, z], "to": [9, 14, z + 1], "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45},
                 "faces": faces("#cage", (4, 0, 12, 16))}
                for z in (2.5, 12.5)
            ],
            *[
                {"from": [x, 0, 7], "to": [x + 1, 14, 9], "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45},
                 "faces": faces("#cage", (4, 0, 12, 16))}
                for x in (2.5, 12.5)
            ],
            # 顶盖：y 22.5° 扭转，上表面贴图转 90°
            {"from": [3, 14, 3], "to": [13, 15.5, 13], "rotation": {"origin": [8, 14, 8], "axis": "y", "angle": 22.5},
             "faces": faces("#cage", (0, 0, 16, 16), rot={"up": 90})},
            # 吊环：x 轴 -22.5°
            {"from": [7, 15.5, 7.5], "to": [9, 18, 8.5], "rotation": {"origin": [8, 15.5, 8], "axis": "x", "angle": -22.5},
             "faces": faces("#cage", (6, 0, 10, 4))},
        ],
    }
    glyph_model = {"parent": "minecraft:item/generated", "textures": {"layer0": "textures/glyph.png"}}
    icicle_model = {
        "textures": {"ice": "textures/icicle.png", "particle": "#ice"},
        "elements": [
            {"from": [7, 0, 7], "to": [9, 12, 9], "rotation": {"origin": [8, 0, 8], "axis": "z", "angle": 22.5}, "faces": faces("#ice", (6, 0, 10, 16))},
            {"from": [7.5, 0, 7.5], "to": [8.5, 7, 8.5], "rotation": {"origin": [8, 0, 8], "axis": "z", "angle": -45}, "faces": faces("#ice", (7, 0, 9, 16))},
        ],
    }
    for name, data in (("lantern", lantern), ("glyph", glyph_model), ("icicle", icicle_model)):
        (m / f"{name}.json").write_text(json.dumps(data, indent=2) + "\n")


def r3(v):
    return [round(x, 4) for x in v]


def write_source():
    orbit = []
    for k in range(0, 9):
        t = 10 + k * 7
        a = k * math.pi / 4
        orbit.append((t, a))
    glyphs = []
    for gi, phase in enumerate((0.0, math.pi)):
        kfs = []
        for t, a in orbit:
            aa = a + phase
            kfs.append({"tick": t, "translation": r3([math.cos(aa) * 1.6, 1.3 + 0.2 * math.sin(aa * 2), math.sin(aa) * 1.6]),
                        "rotation": [0, round(-math.degrees(aa) + 90, 3), 0], "scale": [0.8, 0.8, 0.8]})
        glyphs.append({"id": f"glyph_{'ab'[gi]}", "model": "glyph", "spawnTick": 10, "despawnTick": 66, "keyframes": kfs})
    icicles = []
    for i in range(4):
        a = i * math.pi / 2 + math.pi / 4
        d = [math.cos(a), math.sin(a)]
        icicles.append({
            "id": f"icicle_{i}", "model": "icicle", "spawnTick": 50, "despawnTick": 78, "brightness": 13,
            "keyframes": [
                {"tick": 50, "translation": r3([d[0] * 0.3, 1.0, d[1] * 0.3]), "rotation": [0, round(-math.degrees(a), 3), 0], "scale": [0.5, 0.5, 0.5]},
                {"tick": 62, "translation": r3([d[0] * 2.2, 1.9, d[1] * 2.2]), "rotation": [0, round(-math.degrees(a), 3), -60], "scale": [0.9, 0.9, 0.9], "ease": "smooth"},
                {"tick": 78, "translation": r3([d[0] * 2.8, 0.2, d[1] * 2.8]), "rotation": [0, round(-math.degrees(a), 3), -120], "scale": [0.2, 0.2, 0.2]},
            ],
        })
    src = {
        "format": "studio-fx-source", "formatVersion": 1,
        "id": "frost_lantern", "version": "0.1.0", "namespace": "glacierfx",
        "title": "霜灯（第二示例）",
        "durationTicks": 80,
        "anchor": {"mode": "fixed"},
        "models": [
            {"id": "lantern_dim", "model": "models/lantern.json"},
            {"id": "lantern_lit", "model": "models/lantern.json", "textures": {"core": "textures/core_lit.png"}},
            {"id": "glyph", "model": "models/glyph.json"},
            {"id": "icicle", "model": "models/icicle.json"},
        ],
        "entities": [
            {"id": "lantern", "model": "lantern_dim", "spawnTick": 0, "despawnTick": 80, "brightness": 12, "viewRange": 1.0,
             "keyframes": [
                 {"tick": 0, "translation": [0, 0.2, 0], "scale": [0.3, 0.3, 0.3], "ease": "smooth"},
                 {"tick": 14, "translation": [0, 1.0, 0], "rotation": [0, 0, 0], "scale": [1.6, 1.6, 1.6]},
                 {"tick": 44, "translation": [0, 1.2, 0], "rotation": [0, 180, 0], "scale": [1.6, 1.6, 1.6]},
                 {"tick": 66, "translation": [0, 1.1, 0], "rotation": [0, 300, 10], "scale": [1.9, 1.9, 1.9], "ease": "smooth"},
                 {"tick": 80, "translation": [0, 0.4, 0], "rotation": [0, 360, 0], "scale": [0.1, 0.1, 0.1]},
             ],
             "modelSwaps": [{"tick": 30, "model": "lantern_lit"}]},
            *glyphs,
            *icicles,
        ],
        "particles": [
            {"pattern": "point", "start": 30, "end": 66, "every": 3, "entity": "lantern", "offset": [0, 0.4, 0],
             "particle": "minecraft:soul_fire_flame", "count": 2, "spread": [0.15, 0.2, 0.15], "speed": 0.01},
            {"pattern": "burst", "start": 50, "end": 51, "offset": [0, 1.2, 0], "particle": "minecraft:snowflake", "points": 40, "radius": 0.3, "speed": 0.2},
            {"pattern": "ring", "start": 14, "end": 66, "every": 4, "offset": [0, 0.05, 0], "radius": 2.0, "points": 16, "spin": 0.25,
             "particle": "minecraft:dust", "color": [0.6, 0.85, 1.0], "size": 1.0},
            {"pattern": "burst", "start": 30, "end": 31, "entity": "lantern", "particle": "minecraft:end_rod", "points": 16, "radius": 0.2, "speed": 0.12},
        ],
        "sounds": [
            {"tick": 30, "sound": "minecraft:block.amethyst_block.chime", "volume": 1.0, "pitch": 1.4},
            {"tick": 50, "sound": "minecraft:block.glass.break", "volume": 0.8, "pitch": 1.2},
        ],
        "meta": {"author": "studio delivery example", "license": "CC0-1.0（程序生成的原创内容）"},
    }
    (HERE / "frost_lantern.fx.json").write_text(json.dumps(src, indent=2, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    write_textures()
    write_models()
    write_source()
