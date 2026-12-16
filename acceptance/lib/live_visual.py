"""Match real item display targets to the offline preview and check visible pixels."""
import math
import re
import struct
import subprocess
import time
from pathlib import Path

from live_project import load, preview_bundle, require, save

POSITION = 0.25
ANGLE = 10
TIMING = 1


def second(line):
    h, m, s = map(int, re.match(r"^\[(\d+):(\d+):(\d+)\]", line).groups())
    return h * 3600 + m * 60 + s


def combat_clock(check, name=None):
    row, = [line for line in check.server("scb list", name) if f": {check.sid} running/running " in line]
    # Both scb and studiofx report the NEXT tick. NBT describes the last tick.
    return second(row), int(re.search(r" tick (\d+) world", row)[1]) - 1


def bone_snapshot(lines, instance):
    # One synchronous server command enumerates all displays. Logging the NBT
    # can cross a wall-clock second even though the game has not advanced.
    group = [line for line in lines if f'"studiofxplayer:instance": "{instance}"' in line]
    require(group, "未采到指定播放实例的骨骼快照")
    start = second(group[0])
    elapsed = [(second(line) - start) % 86400 for line in group]
    require(elapsed == sorted(elapsed) and elapsed[-1] <= 1, "单次骨骼查询的日志时序异常")
    ids = [re.search(r"\bUUID: \[I; ([^\]]+)\]", line) for line in group]
    require(all(ids) and len({m[1] for m in ids}) == len(group), "骨骼快照缺少实体标识或重复")
    return start, group


def capture(check, trigger):
    target = min(32, check.info["duration"] - 6)
    require(target >= 12, "动画时长不足以采集两组独立的实机骨骼快照")
    offset = check.info["binding"]["yOffset"]
    pitch = round(-math.degrees(math.atan2(offset + 1.3 - 1.62, 2.5)), 2)
    check.server(f"tp {check.player} 0.5 -60 -2.0 0 {pitch}")
    camera = check.mct("position", "get", name="camera")
    require(all(abs(camera[k] - v) < 0.01 for k, v in zip(("x", "y", "z", "yaw", "pitch"),
            (0.5, -60, -2, 0, pitch))), "客户端机位不符")
    check.shot("background")
    deadline = time.monotonic() + trigger / 5 + 20
    while combat_clock(check)[1] < trigger - 10:
        require(time.monotonic() < deadline, "战斗未推进到动画采样窗口")
    require("1.0 per second" in "\n".join(check.server("tick rate 1")), "无法固定采集时钟")
    start, tick = combat_clock(check, "clock-start")
    # With Paper at 1 TPS, log seconds and the screenshot's filesystem timestamp
    # share the same local clock. Check the entire interval against BOTH plugins.
    now = time.time()
    local = time.localtime(now)
    start_epoch = int(now) - (local.tm_hour * 3600 + local.tm_min * 60 + local.tm_sec - start) % 86400
    t0 = start_epoch + trigger - tick
    require(abs(t0 - now) < 40, "未能定位播放起点")

    def wait_for(frame):
        time.sleep(max(0, t0 + frame - 0.35 - time.time()))

    wait_for(target - 10)
    fx_id = check.info["binding"]["effectId"]
    rows = check.server("studiofx list", "player-clock")
    row, = [line for line in rows if f" {fx_id}@" in line]
    instance, fx_tick, duration = re.search(r"([0-9a-f-]{36})\s+\S+\s+tick (\d+)/(\d+)\s+PLAYING", row).groups()
    require(int(duration) == check.info["duration"], "播放器动画时长不符")
    snapshots = []
    check.evidence("clock", check.out / "player-clock.json")
    for n, frame in enumerate((target - 7, target - 3)):
        wait_for(frame)
        lines = check.server("execute as @e[tag=studiofx.display] run data get entity @s", f"bones-{n}")
        snapshots.append(bone_snapshot(lines, instance))
        check.evidence(f"bones-{n}", check.out / f"bones-{n}.json")
    wait_for(target - 0.45)
    path = check.shot("skill")
    end, last_tick = combat_clock(check, "clock-end")
    require((end - start) % 86400 == last_tick - tick, "采集期间战斗时钟与 Paper 1 TPS 不符")
    require(check.mct("position", "get", name="camera-end") == camera, "技能截图期间机位发生变化")
    return {"camera": camera, "start": start, "tick": tick, "fxTime": second(row), "expectedTrigger": trigger,
            "fxTick": int(fx_tick) - 1, "snapshots": snapshots, "target": target,
            "photoTick": tick + int(path.stat().st_mtime) - start_epoch}


def vector(line, key):
    values = re.search(r"\b" + key + r": \[([^]]+)\]", line)[1]
    return [float(x.strip().rstrip("fd")) for x in values.split(",")]


def entity(line):
    return {"model": re.search(r'"minecraft:item_model": "([^"]+)"', line)[1],
            "pos": vector(line, "Pos"), "rotation": vector(line, "Rotation"),
            **{k: vector(line, k) for k in ("translation", "left_rotation", "right_rotation", "scale")},
            "duration": int(re.search(r"\binterpolation_duration: (\d+)", line)[1])}


def targets(timeline, tick):
    for obj in timeline["entities"]:
        if obj["spawnTick"] <= tick < obj.get("cancelTick", timeline["durationTicks"]):
            state = obj.copy()
            for update in obj["updates"]:
                if update["tick"] <= tick:
                    state.update(update)
            yield state


def degrees(a, b):
    dot = sum(x * y for x, y in zip(a, b)) / (math.hypot(*a) * math.hypot(*b))
    return math.degrees(2 * math.acos(min(1, abs(dot))))


def rotate(position, yaw, local):
    x, y, z = local
    c, s = math.cos(math.radians(yaw)), math.sin(math.radians(yaw))
    return [position[0] + c*x - s*z, position[1] + y, position[2] + s*x + c*z]


def match(actual, timeline, tick, origin):
    pool = list(targets(timeline, tick))
    if not pool or len(pool) != len(actual):
        return None
    distances, angles = [], []
    for item in actual:
        candidates = [e for e in pool if e["itemModel"] == item["model"]]
        if not candidates:
            return None
        expected = min(candidates, key=lambda e: math.dist(item["translation"], e["transformation"]["translation"]))
        pool.remove(expected)
        tr = expected["transformation"]
        yaw, pitch = item["rotation"]
        if item["duration"] != expected["interpolationDuration"] or math.dist(tr["scale"], item["scale"]) > 0.001:
            return None
        distances.extend([math.dist(item["pos"], origin),
                          math.dist(rotate(item["pos"], yaw, item["translation"]),
                                    rotate(origin, expected["yaw"], tr["translation"]))])
        angles.extend([abs((yaw - expected["yaw"] + 180) % 360 - 180), abs(pitch),
                       degrees(item["left_rotation"], tr["left_rotation"]),
                       degrees(item["right_rotation"], tr["right_rotation"])])
    return {"positionBlocks": max(distances), "angleDegrees": max(angles), "entities": len(actual)}


def measure(lines, timeline, tick, origin):
    actual = [entity(line) for line in lines]
    for delta in (0, -1, 1):
        metrics = match(actual, timeline, tick + delta, origin)
        if metrics and metrics["positionBlocks"] <= POSITION and metrics["angleDegrees"] <= ANGLE:
            return dict(metrics, tick=tick, tickDelta=delta)
    raise ValueError(f"第 {tick} tick 的模型、位置、朝向、缩放或插值与离线骨骼轨道不匹配")


def pixels(path):
    # Decode both images with the same filter. Keep the native PNGs as evidence.
    return subprocess.check_output(["ffmpeg", "-v", "error", "-i", path, "-vf", "scale=640:360:flags=area",
                                    "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])


def visible(live, before, frame, background):
    a, b, c, d = map(pixels, (live, before, frame, background))
    require(len(a) == len(b) == len(c) == len(d) == 640 * 360 * 3, "截图解码失败")
    # The offline frame only includes FX. Compare visible model pixels, not
    # the sky, the actor or the HUD. Allow two analysis pixels for rasterization.
    foreground = [i for i in range(0, len(c), 3) if max(abs(c[i+j] - d[i+j]) for j in range(3)) > 48]
    matched = 0
    offsets = [3*(y*640+x) for y in range(-2, 3) for x in range(-2, 3)]
    for i in foreground:
        for delta in offsets:
            k = i + delta
            if not 0 <= k < len(a) or k // 1920 - i // 1920 != round(delta / 1920):
                continue
            if (max(abs(a[k+j] - b[k+j]) for j in range(3)) > 28 and
                    max(abs(a[k+j] - c[i+j]) for j in range(3)) <= 50):
                matched += 1
                break
    require(len(foreground) >= 40 and matched / len(foreground) >= 0.35,
            f"实机画面未核实技能可见性，前景像素对应 {matched}/{len(foreground)}")
    return {"offlinePixels": len(foreground), "matchedPixels": matched}


def check_visual(check, sample, replay, event_tick):
    def relative(second_of_day):
        return sample["tick"] + (second_of_day - sample["start"]) % 86400 - event_tick
    require(abs(event_tick - sample["expectedTrigger"]) <= TIMING, "实机技能触发与离线预期不符")
    timing = sample["fxTick"] - relative(sample["fxTime"])
    shot = sample["photoTick"] - event_tick
    require(abs(timing) <= TIMING and abs(shot - sample["target"]) <= TIMING,
            f"技能时机超差，播放器偏差 {timing}，截图 tick {shot}，目标 {sample['target']}")
    frames = [relative(t) for t, _ in sample["snapshots"]]
    require(0 <= frames[0] < frames[1] < shot < check.info["duration"], "采样点未覆盖播放过程")
    camera = sample["camera"]
    actor = next(a for a in replay["frames"][sample["photoTick"]]["actors"] if a["id"] == "boss")
    x, y, z = actor["pos"]
    origin = [0.5 + x, -60 + y - 64 + check.info["binding"]["yOffset"], 0.5 + z]
    eye = [camera["x"] - origin[0], camera["y"] + 1.62 - origin[1], camera["z"] - origin[2]]
    target = [eye[0], eye[1] - math.sin(math.radians(camera["pitch"])), eye[2] + math.cos(math.radians(camera["pitch"]))]
    bundle, output = check.out / "preview-input", check.out / "preview"
    preview_bundle(check.dist, bundle, check.info)
    live = check.out / "skill.png"
    with live.open("rb") as f:
        width, height = struct.unpack(">II", f.read(24)[16:])
    require(abs(width / height - 16 / 9) < 0.01, "客户端画幅不是 16:9")
    binary = Path(__file__).resolve().parents[2] / "target/debug/studio-fx-preview"
    summary = check.out / "render.json"
    check.run(binary, bundle, "--out", output, "--ticks", ",".join(map(str, frames + [shot])),
              "--eye", ",".join(map(str, eye)), "--target", ",".join(map(str, target)),
              "--anchor-yaw", str(actor["yaw"]), "--size", f"{width}x{height}", "--fov", "70",
              "--time", "day", "--gamma", "0.5", "--no-ground", "--no-video", "--stage", "flat",
              "--entity-states", output=summary)
    effect, = load(summary)["effects"]
    require(effect["faithfulModels"] and not effect["errors"] and effect["frames"] == 3, "离线预览使用回退模型")
    folder = output / effect["dir"]
    timeline = load(folder / "itemfx.timeline.json")
    measures = [measure(lines, timeline, tick, origin) for tick, (_, lines) in zip(frames, sample["snapshots"])]
    def pose(lines):
        return sorted((e["translation"], e["left_rotation"], e["scale"]) for e in map(entity, lines))
    require(pose(sample["snapshots"][0][1]) != pose(sample["snapshots"][1][1]),
            "两次实机采样未观察到骨骼运动")
    frame = folder / f"frames/tick_{shot}.png"
    check.evidence("offline", frame)
    metrics = {"triggerTick": event_tick, "expectedTrigger": sample["expectedTrigger"],
               "camera": camera, "eye": eye, "origin": origin,
               "playerTickDelta": timing, "shotTick": shot, "targetTick": sample["target"], "samples": measures}
    save(check.out / "alignment.json", metrics)
    check.evidence("alignment", check.out / "alignment.json")
    metrics["visible"] = visible(live, check.out / "background.png", frame, folder / "frames/background.png")
    save(check.out / "alignment.json", metrics)
