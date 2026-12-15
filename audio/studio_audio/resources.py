"""声音资源：原版 assets 索引（只读）+ 资源包（目录或 zip），按原版规则合并 sounds.json 并按种子选音。

报告里只记逻辑位置（层标签、索引 id、对象哈希、包内路径），不记本机绝对路径。
"""

import hashlib
import json
import os
import zipfile

from .dsp import JavaRandom

DEFAULT_ATTENUATION = 16


def split_id(ident: str, default_ns: str = "minecraft"):
    if ":" in ident:
        ns, path = ident.split(":", 1)
    else:
        ns, path = default_ns, ident
    return ns, path


def valid_id(ns: str, path: str) -> bool:
    ok_ns = all(c in "abcdefghijklmnopqrstuvwxyz0123456789_-." for c in ns) and ns != ""
    ok_p = all(c in "abcdefghijklmnopqrstuvwxyz0123456789_-./" for c in path) and path != ""
    return ok_ns and ok_p


class Layer:
    """一层资源：label 写进报告；read(rel) 读 assets 下相对路径。"""

    label = ""
    origin = ""

    def read(self, rel: str):
        raise NotImplementedError

    def namespaces(self):
        raise NotImplementedError

    def ref(self, rel: str) -> dict:
        return {"origin": self.origin, "layer": self.label, "path": f"assets/{rel}"}


class DirPack(Layer):
    origin = "pack"

    def __init__(self, path: str, label: str):
        self.root = path
        self.label = label

    def read(self, rel):
        p = os.path.join(self.root, "assets", *rel.split("/"))
        if os.path.isfile(p):
            with open(p, "rb") as f:
                return f.read()
        return None

    def namespaces(self):
        a = os.path.join(self.root, "assets")
        return sorted(d for d in os.listdir(a) if os.path.isdir(os.path.join(a, d))) if os.path.isdir(a) else []


class ZipPack(Layer):
    origin = "pack"

    def __init__(self, path: str, label: str):
        self.zf = zipfile.ZipFile(path)
        self.names = set(self.zf.namelist())
        self.label = label

    def read(self, rel):
        n = "assets/" + rel
        return self.zf.read(n) if n in self.names else None

    def namespaces(self):
        return sorted({n.split("/")[1] for n in self.names if n.startswith("assets/") and n.count("/") >= 2})


class VanillaIndex(Layer):
    """assets/indexes/<id>.json + assets/objects/<xx>/<hash>。读取时核对大小与 SHA-1。"""

    origin = "vanilla"

    def __init__(self, assets_root: str, index: str):
        p = index if os.path.isfile(index) else os.path.join(assets_root, "indexes", f"{index}.json")
        if not os.path.isfile(p):
            raise FileNotFoundError(f"找不到资产索引 `{os.path.basename(index)}`")
        with open(p, "rb") as f:
            self.objects = json.load(f)["objects"]
        self.root = assets_root
        self.index_id = os.path.splitext(os.path.basename(p))[0]
        self.label = f"vanilla-index:{self.index_id}"

    def read(self, rel):
        o = self.objects.get(rel)
        if not o:
            return None
        h = o["hash"]
        p = os.path.join(self.root, "objects", h[:2], h)
        if not os.path.isfile(p):
            raise IntegrityError(f"索引里有 `{rel}`，但对象 {h} 不在本机 objects 目录")
        with open(p, "rb") as f:
            b = f.read()
        if len(b) != o["size"] or hashlib.sha1(b).hexdigest() != h:
            raise IntegrityError(f"对象 {h}（{rel}）大小或 SHA-1 与索引不符")
        return b

    def namespaces(self):
        return sorted({k.split("/")[0] for k in self.objects if k.endswith("/sounds.json") and k.count("/") == 1})

    def ref(self, rel):
        o = self.objects.get(rel) or {}
        return {"origin": "vanilla", "layer": self.label, "path": rel, "object": o.get("hash")}


class IntegrityError(Exception):
    pass


def open_pack(path: str) -> Layer:
    label = os.path.basename(os.path.normpath(path))
    if os.path.isdir(path):
        return DirPack(path, label)
    if zipfile.is_zipfile(path):
        return ZipPack(path, label)
    raise FileNotFoundError(f"资源包 `{label}` 既不是目录也不是 zip")


class Library:
    """layers 低→高优先级（第 0 层通常是原版）。合并规则同原版：逐层追加，`replace: true` 先清空。"""

    def __init__(self, layers, fallback=None):
        self.layers = list(layers)
        self.events = {}  # "ns:path" -> {"entries": [...], "layers": [labels]}
        self.load_diags = []
        self.fallback = fallback
        self._merge_layers()
        if fallback is not None:
            # 回退只填补空缺：任何真实层定义过的键（哪怕条目全缺失）都不碰，避免合成变体混进真实条目的加权选音
            for key, ents in fallback.registrations():
                if key not in self.events:
                    self.events[key] = {"entries": ents, "layers": [fallback.label]}

    def _merge_layers(self):
        for layer in self.layers:
            for ns in layer.namespaces():
                rel = f"{ns}/sounds.json"
                try:
                    raw = layer.read(rel)
                except IntegrityError as e:
                    self.load_diags.append(diag("error", "asset_integrity", f"{layer.label}#{rel}", str(e)))
                    continue
                if raw is None:
                    continue
                try:
                    doc = json.loads(raw.decode("utf-8-sig"))
                    if not isinstance(doc, dict):
                        raise ValueError("顶层不是对象")
                except Exception as e:  # noqa: BLE001
                    self.load_diags.append(diag("error", "bad_sounds_json", f"{layer.label}#{rel}", f"sounds.json 无法解析：{e}"))
                    continue
                for ev, reg in doc.items():
                    self._merge(layer, ns, ev, reg)

    def _merge(self, layer, ns, ev, reg):
        key = f"{ns}:{ev}"
        ptr = f"{layer.label}#assets/{ns}/sounds.json/{ev}"
        if not isinstance(reg, dict) or not isinstance(reg.get("sounds", []), list):
            self.load_diags.append(diag("error", "bad_sounds_json", ptr, "事件注册必须是含 sounds 数组的对象"))
            return
        slot = self.events.get(key)
        if slot is None or reg.get("replace") is True:
            slot = {"entries": [], "layers": []}
            self.events[key] = slot
        slot["layers"].append(layer.label)
        for i, e in enumerate(reg.get("sounds", [])):
            ent = normalize_entry(e)
            if ent is None:
                self.load_diags.append(diag("error", "bad_sounds_json", f"{ptr}/sounds/{i}", "声音条目格式不对"))
                continue
            ent["declaredIn"] = layer.label
            slot["entries"].append(ent)

    def find_file(self, name: str):
        """`ns:path` → assets/ns/sounds/path.ogg，从最高层往下找。返回 (layer, rel, bytes)。"""
        ns, path = split_id(name)
        fb = self.fallback
        if fb is not None and ns == fb.file_ns:
            # 合成文件只由回退层提供，资源包不能冒名顶替（否则会被标成合成来源）
            rel = fb.file_rel(path)
            b = fb.read(rel)
            return (fb if b is not None else None), rel, b
        rel = f"{ns}/sounds/{path}.ogg"
        for layer in reversed(self.layers):
            b = layer.read(rel)
            if b is not None:
                return layer, rel, b
        return None, rel, None

    def weight(self, key: str, stack=()):
        slot = self.events.get(key)
        if slot is None or key in stack:
            return 0
        total = 0
        for e in slot["entries"]:
            if e["type"] == "event":
                total += self.weight(qualify(e["name"]), stack + (key,))
            else:
                total += e["weight"]
        return total

    def select(self, key: str, rng: JavaRandom, stack=()):
        """原版 WeighedSoundEvents.getSound：nextInt(总权重)，逐条减权；event 条目递归。

        返回 (chain, error)。chain 是从外到内的条目列表；最后一条是文件条目。
        """
        if key in stack:
            return None, ("sound_event_cycle", " → ".join(stack + (key,)))
        cyc = self.cycle(key, stack)
        if cyc:
            return None, ("sound_event_cycle", " → ".join(cyc))
        slot = self.events.get(key)
        if slot is None:
            return None, ("unknown_sound_event", key)
        total = self.weight(key, stack)
        if not slot["entries"] or total <= 0:
            return None, ("empty_sound_event", key)
        j = rng.next_int(total)
        for e in slot["entries"]:
            w = self.weight(qualify(e["name"]), stack + (key,)) if e["type"] == "event" else e["weight"]
            j -= w
            if j < 0:
                if e["type"] == "event":
                    inner, err = self.select(qualify(e["name"]), rng, stack + (key,))
                    if err:
                        return None, err
                    return [e] + inner, None
                return [e], None
        return None, ("empty_sound_event", key)

    def cycle(self, key: str, stack=()):
        if key in stack:
            return stack[stack.index(key):] + (key,)
        for e in (self.events.get(key) or {}).get("entries", []):
            if e["type"] == "event":
                c = self.cycle(qualify(e["name"]), stack + (key,))
                if c:
                    return c
        return None

    def all_files(self, key: str, stack=()):
        """事件可能选到的全部文件条目（用于缺文件的严格检查）。"""
        slot = self.events.get(key)
        if slot is None or key in stack:
            return []
        out = []
        for e in slot["entries"]:
            if e["type"] == "event":
                out += self.all_files(qualify(e["name"]), stack + (key,))
            else:
                out.append(e)
        return out


def qualify(name: str) -> str:
    ns, path = split_id(name)
    return f"{ns}:{path}"


def normalize_entry(e):
    if isinstance(e, str):
        e = {"name": e}
    if not isinstance(e, dict) or not isinstance(e.get("name"), str):
        return None
    t = e.get("type", "file")
    if t not in ("file", "event"):
        return None
    try:
        return {
            "name": e["name"], "type": t,
            "volume": float(e.get("volume", 1.0)), "pitch": float(e.get("pitch", 1.0)),
            "weight": int(e.get("weight", 1)), "stream": bool(e.get("stream", False)),
            "attenuation_distance": int(e.get("attenuation_distance", DEFAULT_ATTENUATION)),
        }
    except (TypeError, ValueError):
        return None


def diag(severity, code, pointer, message, **extra):
    d = {"severity": severity, "code": code, "pointer": pointer, "message": message}
    d.update(extra)
    return d
