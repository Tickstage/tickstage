"""Data-only visual subset and sound event closure. Never extract a JAR to disk."""
import io
import json
import re
import stat
import zipfile

from .official import MIB, VERSION, json_object, require, sound_object

VISUAL = re.compile(
    r"assets/minecraft/(?:(?:models|particles|items|blockstates)/[a-z0-9_./-]+\.json"
    r"|textures/[a-z0-9_./-]+\.png(?:\.mcmeta)?)"
)
REGISTRY = "minecraft/sounds.json"


def visual_zip(client):
    out = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(client)) as src, zipfile.ZipFile(
        out, "w", allowZip64=False
    ) as dst:
        seen = set()
        total = 0
        for entry in src.infolist():
            name = entry.orig_filename
            if name != "version.json" and not VISUAL.fullmatch(name):
                continue
            require(name not in seen and len(name) <= 512 and
                    all(p not in ("", ".", "..") for p in name.split("/")) and
                    stat.S_IFMT(entry.external_attr >> 16) in (0, stat.S_IFREG),
                    "ZIP 资源路径非法或重复", "archive")
            seen.add(name)
            total += entry.file_size
            require(entry.file_size <= 16 * MIB and total <= 192 * MIB and len(seen) < 65535,
                    "ZIP 资源超限", "archive")
            data = src.read(entry)
            if name == "version.json":
                v = json_object(data)
                pack = v.get("pack_version")
                require(v.get("id") == VERSION and isinstance(pack, dict)
                        and pack.get("resource_major") == 75, "客户端版本或资源包格式不匹配", "archive")
                data = json.dumps({"id": VERSION, "pack_version": {"resource_major": 75}}).encode()
            elif name.endswith(".png"):
                require(data.startswith(b"\x89PNG\r\n\x1a\n"), "贴图格式错误", "archive")
            else:
                json_object(data)
            info = zipfile.ZipInfo(name)
            info.external_attr = (stat.S_IFREG | 0o600) << 16
            dst.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED)
        require("version.json" in seen and all(
            any(n.startswith(f"assets/minecraft/{prefix}/") for n in seen)
            for prefix in ("models", "particles", "textures")
        ), "缺少必要的资源条目", "archive")
    return out.getvalue()


def key(value):
    require(isinstance(value, str), "声音键必须是字符串", "sound_key")
    name = value.removeprefix("minecraft:")
    require(re.fullmatch(r"[a-z0-9_./-]{1,256}", name) and
            all(p not in ("", ".", "..") for p in name.split("/")),
            "仅支持 minecraft 命名空间的有效声音键", "sound_key")
    return name


def closure(keys, events, objects):
    visited = set()
    files = {}

    def visit(name, stack):
        if name in visited:
            return
        require(name not in stack and len(stack) < 64, "声音事件循环引用或过深", "sound_cycle")
        event = events.get(name)
        require(isinstance(event, dict) and isinstance(event.get("sounds"), list)
                and event["sounds"], f"未知或空声音事件 {name}", "sound_missing")
        for item in event["sounds"]:
            if isinstance(item, str):
                item = {"name": item}
            require(isinstance(item, dict), "声音条目错误")
            kind, target = item.get("type", "file"), key(item.get("name"))
            if kind == "event":
                visit(target, stack + (name,))
            else:
                require(kind == "file", "未知声音类型")
                path = f"minecraft/sounds/{target}.ogg"
                files[path] = sound_object(objects, path)
        visited.add(name)

    for event in keys:
        visit(event, ())
    return sorted(visited), files
