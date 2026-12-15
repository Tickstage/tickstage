"""Read-only input checks and visual review. No Java, game runtime or MC Pilot imports."""
from __future__ import annotations

import hashlib
import json
import math
import os
import re
from pathlib import Path
from zipfile import ZipFile

from PIL import Image, ImageDraw

BACKEND = "minecraft-client"
MC = "1.21.11"
STAGE = "overworld-flat-stone-bricks-v1"


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def encode(data):
    return (json.dumps(data, ensure_ascii=False, allow_nan=False, indent=2) + "\n").encode("utf-8")


def write(path, data):
    temp = path.with_suffix(".part")
    temp.write_bytes(encode(data))
    os.replace(temp, path)


def sha(path, algorithm="sha256"):
    digest = hashlib.new(algorithm)
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def member(root, name):
    require(isinstance(name, str) and name and not Path(name).is_absolute(), "只接受相对文件名")
    path = (root / name).resolve(strict=True)
    require(path.is_file() and path.is_relative_to(root.resolve()), "文件超出输入目录")
    return path


def check_png(path, size):
    with Image.open(path) as im:
        require(im.format == "PNG" and list(im.size) == size and im.n_frames == 1, "画面格式或尺寸不一致")
        im.verify()
    return sha(path)


def bundle_files(bundle, effect):
    manifest_path = member(bundle, "manifest.json")
    manifest = read(manifest_path)
    require(manifest["format"] == "studio-fx-bundle" and manifest["formatVersion"] == 1
            and manifest["target"]["minecraft"] == MC, "需要正式的 1.21.11 交付包")
    matches = [e for e in manifest["effects"] if e["id"] == effect]
    require(len(matches) == 1 and re.fullmatch("[a-z0-9_.-]+", effect), "交付包缺少唯一匹配的特效")

    def checked(entry):
        path = member(bundle, entry["path"])
        require(path.stat().st_size == entry["size"] and sha(path) == entry["sha256"]
                and sha(path, "sha1") == entry["sha1"], "正式文件与清单不符")
        return path

    pack = manifest["resourcePack"]
    effect_info = matches[0]
    archive, playback = checked(pack), checked(effect_info["playback"])
    checked(effect_info["preview"])
    with ZipFile(archive) as z:
        require("pack.mcmeta" in z.namelist() and z.testzip() is None, "资源包损坏")
    fx = read(playback)
    require(fx["format"] == "studio-fx-playback" and fx["formatVersion"] == 1
            and fx["effect"]["id"] == effect and fx["target"]["minecraft"] == MC
            and fx["durationTicks"] == effect_info["durationTicks"]
            and all(fx["resourcePack"][k] == pack[k] for k in ("sha1", "sha256")),
            "播放文件、特效或资源包身份不匹配")
    identity = {
        "manifestSha256": sha(manifest_path), "packSha256": pack["sha256"], "packSha1": pack["sha1"],
        "playbackSha256": effect_info["playback"]["sha256"], "durationTicks": fx["durationTicks"],
        "effect": effect, "minecraft": MC,
    }
    return identity, archive, playback


def number(x):
    return type(x) in (int, float) and math.isfinite(x)


def profile(offline):
    """Use the selected offline render's actual inputs. Never derive the camera from image content."""
    report_path, layers_path = member(offline, "report.json"), member(offline, "layers.json")
    report, layers = read(report_path), read(layers_path)
    require(report["format"] == "studio-fx-target-preview-report" and report["formatVersion"] == 2
            and report["verify"]["ok"] is True and report["faithfulModels"] is True
            and layers["format"] == "studio-fx-target-layers" and layers["formatVersion"] == 1,
            "需要通过交付校验的离线特效子目录")
    r, e = report["render"], layers["effect"]
    require(r and r.get("layer", "all") == "all" and r["frames"], "需要完整合成的离线关键帧")
    require(report["effect"] == f"{e['namespace']}:{e['id']}@{e['version']}"
            and layers["resourcePack"]["sha256"] == report["resourcePack"]["sha256"]
            and layers["anchor"]["position"] == [0, 0, 0], "离线报告与图层不一致")
    eye, target, fov = (r["camera"][k] for k in ("eye", "target", "fovY"))
    require(all(len(v) == 3 and all(number(x) for x in v) for v in (eye, target)), "无效机位")
    x, y, z = [a - b for a, b in zip(target, eye)]
    require(math.hypot(x, y, z) > 0 and max(map(abs, eye)) <= 48 and eye[1] > 0, "机位超出测试场地")
    require(number(fov) and 30 <= fov <= 110 and int(fov) == fov, "游戏 FOV 需要 30 到 110 的整数")
    size = r["size"]
    require(len(size) == 2 and all(type(i) is int and 2 <= i <= limit
                                  for i, limit in zip(size, (7680, 4320))), "无效分辨率")
    lighting = report["lighting"]
    require(lighting.get("stage", STAGE) == STAGE and lighting.get("groundTexture") != "none",
            "采集场地需要启用地面，并以 --stage flat 离线渲染")
    gamma = lighting["gamma"]
    require(number(gamma) and 0 <= gamma <= 1 and r["time"] == report["lighting"]["timeOfDay"]
            and type(r["time"]) is int and 0 <= r["time"] < 24000
            and number(layers["anchor"]["yaw"]), "无效时间、亮度或锚点")
    frames, paths = [], set()
    for frame in sorted(r["frames"], key=lambda f: f["tick"]):
        tick = frame["tick"]
        require(number(tick) and 0 <= tick <= 72000 and (not frames or tick > frames[-1]["tick"]),
                "关键帧 tick 必须非负且唯一")
        image = member(offline, frame["file"])
        require(image not in paths, "多个 tick 指向同一离线文件")
        paths.add(image)
        frames.append({"tick": tick, "sha256": check_png(image, size), "path": frame["file"]})
    return {
        "effect": e["id"], "packSha256": layers["resourcePack"]["sha256"],
        "playbackSha256": e["playbackSha256"], "stage": STAGE, "size": size,
        "eye": eye, "target": target, "yaw": math.degrees(math.atan2(-x, z)),
        "pitch": math.degrees(math.atan2(-y, math.hypot(x, z))), "anchorYaw": layers["anchor"]["yaw"],
        "fov": int(fov), "time": r["time"], "gamma": gamma, "frames": frames,
        "offlineReportSha256": sha(report_path), "layersSha256": sha(layers_path),
        "offlineNotes": [n["code"] for n in report.get("notes", []) if "code" in n],
    }


def match_bundle(identity, view):
    require(all(identity[k] == view[k] for k in ("effect", "playbackSha256", "packSha256")),
            "正式交付与离线渲染的特效、资源包或播放文件不一致")


def check_sample(sample, view, tick, run_id):
    """Check the observed camera and timeline, not the appearance of the effect."""
    require(sample["runId"] == run_id and sample["tick"] == tick
            and sample["serverTick"] - sample["startTick"] == math.floor(tick)
            and abs(sample["partialTick"] - (tick % 1)) < 1e-6, "采样时间与服务端事件不一致")
    require(sample["minecraft"] == MC and sample["size"] == view["size"]
            and sample["hudHidden"] is True and sample["clear"] is True
            and sample["time"] == view["time"] and sample["particles"] == "ALL"
            and "file/tickstage.zip" in sample["packs"] and sample["clouds"] == "OFF"
            and sample["renderDistance"] == 6 and sample["renderer"] and sample["glVersion"], "实机版本、资源包或渲染设置不一致")
    require(len(sample["eye"]) == 3 and all(abs(a-b) < 1e-5 for a, b in zip(sample["eye"], view["eye"]))
            and all(abs(sample[k] - view[k]) < 1e-4 for k in ("yaw", "pitch", "fov", "gamma")),
            "实机相机或亮度漂移")


def verify(root, bundle=None):
    return validate_contents(root, read(member(root, "report.json")), bundle)


def validate_contents(root, doc, bundle=None):
    require(doc["schemaVersion"] == 1 and doc["backend"] == BACKEND and doc["state"] == "complete"
            and doc["ok"] is True and doc["cleanup"]["stopped"] is True, "缺少完整实机采集记录")
    view, identity = doc["profile"], doc["bundle"]
    match_bundle(identity, view)
    if bundle is not None:
        require(bundle_files(bundle, view["effect"])[0] == identity, "交付包已变更")
    require(view["frames"] and len(view["frames"]) == len(doc["frames"]), "实机记录缺帧")
    run_id = doc["runId"]
    stage = doc["server"]
    require(stage["runId"] == run_id and stage["minecraft"] == MC and stage["effect"] == view["effect"]
            and stage["packSha1"] == identity["packSha1"] and stage["stage"] == STAGE,
            "服务端身份不一致")
    for k in ("pluginSha256", "paperSha256", "clientSha256", "probeSha256", "directorSha256",
              "mcPilotSha256", "programSha256"):
        require(re.fullmatch("[a-f0-9]{64}", doc["runtime"][k]), "程序身份不完整")
    paths = set()
    for original, frame in zip(view["frames"], doc["frames"]):
        check_sample(frame["sample"], view, original["tick"], run_id)
        path = member(root, frame["path"])
        require(frame["tick"] == original["tick"] and frame["sample"]["startTick"] == stage["startTick"]
                and [frame["width"], frame["height"]] == view["size"]
                and path not in paths and check_png(path, view["size"]) == frame["sha256"],
                "实机帧来源、时刻或文件哈希不一致")
        paths.add(path)
    return doc


def compare(root, offline, destination, *, pending=None):
    """Produce native-size A/B pairs; visual review belongs to the viewer."""
    if pending is None:
        doc = verify(root)
        report_hash = sha(root / "report.json")
    else:
        # Do not publish a complete report until every review image has been written.
        doc = validate_contents(root, pending)
        report_hash = hashlib.sha256(encode(doc)).hexdigest()
    view = profile(offline)
    require(view == doc["profile"], "离线输出或机位已变化，请选择当次验收的原始离线目录")
    destination.mkdir(parents=True, exist_ok=False)
    rows = []
    width, height = view["size"]
    for i, (a, b) in enumerate(zip(view["frames"], doc["frames"])):
        left, right = member(offline, a["path"]), member(root, b["path"])
        require(not left.samefile(right), "不能将一份文件作为两个独立来源")
        pair = Image.new("RGB", (width * 2, height + 32), "#15191e")
        draw = ImageDraw.Draw(pair)
        for path, label, x in [(left, "Offline", 0), (right, "Minecraft", width)]:
            with Image.open(path) as image:
                pair.paste(image.convert("RGB"), (x, 32))
            draw.text((x+8, 8), f"{label}  |  tick {a['tick']:g}", fill="white")
        name = f"pair-{i:04d}.png"
        pair.save(destination / name)
        rows.append({"tick": a["tick"], "path": name, "sha256": sha(destination / name),
                     "offlineSha256": a["sha256"], "gameSha256": b["sha256"],
                     "serverTick": b["sample"]["serverTick"], "partialTick": b["sample"]["partialTick"]})
    result = {"schemaVersion": 1, "ok": True, "runId": doc["runId"], "visualReview": "pending",
              "left": "offline", "right": BACKEND, "effect": view["effect"], "pairs": rows,
              "profile": view, "captureReportSha256": report_hash}
    write(destination / "review.json", result)
    return result
