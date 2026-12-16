"""Load the exact compiler output twice: generate ME's pack, then wear it on the client."""
import gzip
import hashlib
import json
import math
import os
import re
import shutil
import signal
import socket
import sys
import time
import traceback
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "lib"))
from live import Check, HOME, PLUGINS, REPO, SERVER
from live_project import load, read, records, require, save, sha
from live_visual import pixels
from A6_evidence import executed, read_skills

ME = PLUGINS / "ModelEngine"
LOG = SERVER / "logs/latest.log"
PORTS = {"PORT": 39871, "WS_PORT": 39872}
PACK = "accept-me.zip"
# These are independent of submitted models and also occur on an empty bench.
FRESH_INSTALL = (
    "Unable to read the model ID cache file. If the file is missing, ignore this warning.",
    "Unable to activate MineSkin skin generation: Empty API Key",
)


def jar(key, glob):
    env = "TICKSTAGE_" + key + "_JAR"
    files = [Path(os.environ[env])] if env in os.environ else list((REPO / "acceptance/.cache/plugins").glob(glob))
    require(len(files) == 1 and files[0].is_file(), f"请用 {env} 指定唯一的本机插件 jar")
    return files[0].resolve()


class PaperLog:
    """Read one server launch even when Paper rotates latest.log at midnight."""

    def __init__(self, path):
        self.path = path
        self.archives = set(path.parent.glob("*.log.gz"))
        self.previous = sha(path) if path.exists() else None

    def read(self):
        # Startup can also archive the preceding launch. Never reuse its
        # successful model imports, including when it ran just seconds ago.
        for _ in range(50):
            try:
                current = self.path.read_bytes()
                if b"[bootstrap] Loading Paper " in current and hashlib.sha256(current).hexdigest() != self.previous:
                    return current
                parts = []
                for path in set(self.path.parent.glob("*.log.gz")) - self.archives:
                    with gzip.open(path, "rb") as archive:
                        data = archive.read()
                    if hashlib.sha256(data).hexdigest() != self.previous:
                        parts.append(data)
                if len(parts) == 1 and b"[bootstrap] Loading Paper " in parts[0]:
                    return parts[0] + current
            except (FileNotFoundError, EOFError, gzip.BadGzipFile):
                pass  # A rotation or gzip write may still be in progress.
            time.sleep(.1)
        raise ValueError("无法确认本次启动的 Paper 日志，拒绝使用其他场次的记录")


def check_log(text, ids):
    me = re.search(r"\[ModelEngine\] Enabling ModelEngine v(R4\.0\.9(?:\.\d+)*)\s", text)
    mm = re.search(r"\[MythicMobs\].*?MythicMobs(?: Premium)? v(5\.13\.\d+(?:\.\d+)*) .*successfully loaded", text)
    require(me and mm and "running Paper version 1.21.11-" in text, "Paper 或插件版本与目标不符")
    require("MythicMobs configuration file loaded successfully" in text and
            "Compatibility applied: MythicMobs" in text, "MM 未正确加载配置或缺少 ME 兼容层")
    errors = []
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if not re.search(r"ModelEngine|MythicMobs|\[Mythic\]|io\.lumine\.mythic|com\.ticxo\.modelengine|\.bbmodel|(?:Mobs|Skills|DropTables)/.*\.ya?ml", line, re.I):
            continue
        if "/WARN]: [ModelEngine]" in line and line.endswith(FRESH_INSTALL):
            continue
        if line.endswith("/WARN]: [MythicMobs] ") and "[DEPRECATED API]" in "\n".join(lines[i+1:i+4]) and any(
                "ModelEngine" in l for l in lines[i+1:i+6]):
            continue
        if re.search(r"/(?:ERROR|WARN|SEVERE)\]|--(?:Error|Warning)|\b(?:invalid|error|exception)\b|^\s*at .*\.java:", line, re.I) or (
                "[ModelEngine]" in line and re.search(r"fail|unable to", line, re.I)):
            errors.append(line)
    require(not errors, "MM/ME 配置或运行异常\n" + "\n".join(errors[:3]))
    imported = set(re.findall(r"\[ModelEngine\].* Importing ([\w.-]+)\.bbmodel\.", text))
    require(ids <= imported and "Resource pack zipped." in text, f"模型导入或打包不完整 {ids - imported}")
    return {"ModelEngine": me[1], "MythicMobs": mm[1], "models": sorted(ids)}


def assets(pack, ids, sequences):
    # Compare uncompressed model/texture bytes, not timestamped ZIPs.
    with zipfile.ZipFile(pack) as archive:
        paths = archive.namelist()
        require("pack.mcmeta" in paths and archive.testzip() is None, "ME 资源包无效")
        signatures = {}
        for model in ids:
            prefix = f"assets/modelengine/models/{model}/"
            parts = [n for n in paths if n.startswith(prefix) and n.endswith(".json")]
            textures = [n for n in paths if n.startswith(f"assets/modelengine/textures/entity/{model}_") and n.endswith(".png")]
            require(parts and textures, f"资源包缺少 {model} 骨骼或贴图")
            for n in parts + textures:
                signatures[n] = hashlib.sha256(archive.read(n)).hexdigest()
        for texture, order in sequences.items():
            name = f"assets/modelengine/textures/entity/{texture}.mcmeta"
            require(name in paths, f"动画贴图缺少资源包帧序 {texture}")
            actual = json.loads(archive.read(name))["animation"]
            require(actual.get("frames") == order, f"ME 生成贴图帧序不符 {texture}")
            signatures[name] = hashlib.sha256(archive.read(name)).hexdigest()
        return signatures


def moving(clip):
    for track in clip["animators"].values():
        for channel in ("position", "rotation", "scale"):
            keys = [k for k in track["keyframes"] if k["channel"] == channel]
            if len({k["time"] for k in keys}) > 1 and len({str(k["data_points"]) for k in keys}) > 1:
                return True
    return False


def trace(window, boss, model, clips):
    skills = set(boss["casts"].values())
    casts, states = set(), []
    for line in window.splitlines():
        match = re.search(r"\[MythicMobs\] [|+\- ]*Running Skill (\S+) (?:Async|Sync) from MetaSkillMechanic", line)
        if match and match[1] in skills:
            casts.add(match[1])
        if not casts:
            continue
        match = re.search(r"Executing SkillMechanic CustomMechanic:StateMechanic .*\(line: state\{mid=([^;]+);s=([\w.-]+)([^}]*)\} @self", line)
        if not match or match[1] != model:
            continue
        name = match[2]
        require(name in clips, f"运行时引用未知动画 {name}")
        if name in ("idle", "walk", "death", "spawn", "transition") or not moving(clips[name]):
            continue
        speed = re.search(r";speed=([\d.]+)", match[3])
        length = clips[name]["length"] / (float(speed[1]) if speed else 1)
        states.append((line[1:9], name, length))
    return sorted(casts), states


def visual(before, idle, fight):
    # Ignore HUD, hands, sky edges and use only the model-sized central region.
    # Detect a changed silhouette relative to all three idle samples. A chat
    # message, a boss bar or the moving grass outside this region cannot pass.
    def sample(path):
        image = pixels(path)
        require(len(image) == 640 * 360 * 3, "无效截图")
        return [image[i:i+3] for y in range(44, 311, 2) for i in range((y*640+179)*3, (y*640+461)*3, 6)]

    background = sample(before)

    def mask(path):
        return {i for i, (c, b) in enumerate(zip(sample(path), background)) if
                max(abs(c[j]-b[j]) for j in range(3)) > 45}

    still = list(map(mask, idle))
    size = min(map(len, still))
    require(size > 140, "实机画面中没有足够的模型像素")
    spread = max(len(x ^ y) for x in still for y in still)
    require(spread >= max(8, size * .005), "待机时模型轮廓没有变化")
    changes = {}
    for p in fight:
        pose = mask(p)
        if len(pose) >= size * .4:
            changes[p.name] = min(len(pose ^ s) for s in still)
    require(changes, "施法窗口内模型不可见")
    best = max(changes, key=changes.get)
    require(changes[best] > max(spread * 1.1, size * .04), "施法帧没有显示区别于待机的动作")
    return dict(foreground=size, idleDelta=spread, castDelta=changes, strongest=best)


class ModelCheck(Check):
    def __init__(self):
        for key, value in PORTS.items():
            os.environ["TICKSTAGE_BENCH_" + key] = str(value)
        os.environ.setdefault("TICKSTAGE_BENCH_CLIENT", "fabric-tickstage-u14-12111")
        os.environ.setdefault("TICKSTAGE_BENCH_ACCOUNT", "TsU14")
        super().__init__("A12")
        self.env["CARGO_PROFILE_TEST_DEBUG"] = "0"
        self.installed = False
        self.seat = "@e[type=minecraft:armor_stand,tag=tickstage_a12_camera,limit=1]"
        self.seated = False

    def build(self):
        self.jars = [jar("MM", "*[Mm]ythic[Mm]obs*.jar"), jar("ME", "*[Mm]odel[Ee]ngine*.jar")]
        default = REPO / "examples/projects/prism-choir"
        project = Path(os.environ.get("ACCEPT_PROJECT", default)).resolve()
        manifest = load(project / "tickstage.project.json")
        flags = []
        if project == default:
            for flag in load(REPO / "acceptance/fixtures/A12-prism-choir.json"):
                flags.extend(("--accept", flag))
        compiler = REPO / "target/debug/tickstage-compile"
        self.run("cargo", "build", "--locked", "--offline", "-p", "tickstage-compiler")
        dest = self.work / "dist"
        self.run(compiler, "compile", project, "--targets", "mythicmobs,modelengine", "--out", dest,
                 *flags, output=self.work / "compile.json")
        root = dest / manifest["id"]
        reports = {}
        for target in ("mythicmobs", "modelengine"):
            self.run(compiler, "verify", root / target, output=self.work / f"{target}-verify.json")
            path = root / target / "compile-report.json"
            self.evidence(target, path)
            report = reports[target] = load(path)
            require(report["status"] == "ok" and report["plan"]["modelHook"] == "model_engine" and
                    len(report["inventory"]) == len(report["dispositions"]) > 0, "未联合导出或存在未登记的轨道")
        mm = reports["mythicmobs"]
        mobs = mm["output"]["mobs"]
        source = {m["id"]: m for m, _, _ in records(project, manifest, "mobs")}
        key = next((k for k in mm["plan"]["exportMobs"] if mobs[k]["role"] == "boss" and
                    len(mobs[k]["casts"]) >= 2 and source[k].get("model")), None)
        require(key, "需要至少两个技能且绑定了模型的 MM Boss")
        self.boss = mobs[key]
        self.model = source[key]["model"]
        models = reports["modelengine"]["output"]["models"]
        self.ids = set(models)
        require(self.ids == set(manifest["models"]), "导出与工程模型清单不符")
        self.sequences = {tex["name"]: list(map(int, tex["frame_order"].split()))
                          for item in models.values()
                          for tex in load(root / "modelengine" / item["path"])["textures"]
                          if tex.get("frame_order")}
        self.result["evidence"]["textureFrames"] = self.sequences
        model = models[self.model]
        self.box = model["hitbox"]
        blueprint = load(root / "modelengine" / model["path"])
        self.clips = {a["name"]: a for a in blueprint["animations"]}
        require("idle" in self.clips and moving(self.clips["idle"]), "Boss 缺少动态 idle 片段")
        self.plugins = self.work / "plugins"
        shutil.copytree(root / "modelengine/plugins", self.plugins)
        for folder in ("Mobs", "Skills", "DropTables"):
            path = root / "mythicmobs" / folder
            if path.is_dir():
                shutil.copytree(path, self.plugins / "MythicMobs" / folder)
        dialogs = self.plugins / "MythicMobs/dialogs"
        dialogs.mkdir()
        (dialogs / "ExampleDialogs.yml").write_text("# Disable unrelated stock quests\n")
        self.result["evidence"].update(boss=self.boss["name"], model=self.model, source=model["source"])

    def launch(self, *flags):
        require(not (HOME / "state.env").exists(), "测试台已有运行记录")
        for port in PORTS.values():
            with socket.socket() as s:
                # Paper and mct may still have sockets in TIME_WAIT from
                # the pack generation round. Never select a different port.
                s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                s.bind(("127.0.0.1", port))
        self.paper_log = PaperLog(LOG)
        self.up(*flags, *(arg for path in [*self.jars, self.plugins] for arg in ("--plugin", path)))
        self.pid()
        self.mct("info")
        deadline = time.monotonic()+45
        while b"Resource pack zipped." not in self.paper_log.read():
            require(time.monotonic() < deadline, "ME 没有完成资源包生成")
            time.sleep(.2)
        self.result["evidence"]["loaded"] = check_log(self.paper_log.read().decode(), self.ids)
        cache = load(ME / ".data/cache.json")["cache"]
        parts = sorted({p for item in cache.values() for p in item["cachedId"] if p.split(":")[0] in self.ids})
        require({p.split(":")[0] for p in parts} == self.ids, "ME 注册表缺少工程模型")
        save(self.work / "registered.json", parts)
        self.evidence("registered", self.work / "registered.json")
        return assets(ME / "resource pack.zip", self.ids, self.sequences)

    def start(self):
        require(self.game.resolve().is_relative_to(REPO) and not self.game.is_symlink(), "只允许本 checkout 独立客户端")
        first = self.launch()
        self.down()
        self.preserve("generate")
        options = self.game / "options.txt"
        pack = self.game / "resourcepacks" / PACK
        require(not options.is_symlink() and not pack.is_symlink() and
                pack.parent.resolve().is_relative_to(self.game.resolve()), "客户端目录异常")
        self.options = options.read_bytes()
        config = read(options)
        for key, value in {"resourcePacks": f'["file/{PACK}"]', "guiScale": "2", "fov": "0.0",
                           "fovEffectScale": "0.0", "bobView": "false", "renderClouds": '"false"',
                           "chatVisibility": "2"}.items():
            config, count = re.subn(rf"(?m)^{key}:.*$", f"{key}:{value}", config)
            require(count == 1, f"客户端缺少 {key} 设置")
        self.previous_pack = pack.read_bytes() if pack.exists() else None
        self.installed = True
        shutil.copyfile(ME / "resource pack.zip", pack)
        self.result["evidence"]["packSha256"] = sha(pack)
        options.write_text(config)
        second = self.launch("--no-build")
        self.live_pid = self.pid()
        require(first == second == assets(pack, self.ids, self.sequences), "两次生成或客户端安装的模型资源不一致")
        client = read(self.game / "logs/latest.log")
        loaded = re.findall("Reloading ResourceManager: (.*)", client)
        require(loaded and loaded[-1] == f"vanilla, file/{PACK}", "客户端未加载本次 ME 资源包")
        require(not re.search(r"(?im)^.*(?:WARN|ERROR).*modelengine[:/]",client), "客户端解析模型失败")

    def preserve(self, label):
        for kind, root in (("paper", SERVER), ("client", self.game)):
            path = self.work / f"{label}-{kind}.log"
            if (root / "logs/latest.log").is_file():
                if kind == "paper":
                    path.write_bytes(self.paper_log.read())
                else:
                    shutil.copyfile(root / "logs/latest.log", path)
                self.evidence(path.stem, path)

    def clear_ground(self, phase):
        # Only inside a bench started and guarded by this check, and only
        # loose drops in the small arena that the local observer has loaded.
        require(self.started and self.pid() == self.live_pid, "测试台已更换，拒绝清理")
        drops = [f"@e[type=minecraft:{kind},x=0,y=-60,z=0,distance=..24]"
                 for kind in ("item", "experience_orb")]
        for selector in drops:
            self.server(f"minecraft:execute in minecraft:overworld run minecraft:kill {selector}")
        conditions = " ".join(f"unless entity {selector}" for selector in drops)
        label = f"ground-{phase}"
        reply = self.server(f"minecraft:execute in minecraft:overworld {conditions} "
                            f"run minecraft:data get entity {self.player} Pos", label)
        position = re.compile(r"^(?:\[\d\d:\d\d:\d\d\] \[Server thread/INFO\]: )?"
                              + re.escape(self.player) + r" has the following entity data: \[.+\]$")
        require(any(position.fullmatch(line) for line in reply), "未收到观察者的场地验空回执")
        self.evidence(label, self.work / f"{label}.json")

    def exercise(self):
        boss, entity, player = self.boss["name"], self.boss["type"].lower(), self.player
        require(re.fullmatch("[a-z0-9_]+", entity) and re.fullmatch("[a-zA-Z0-9_-]+", boss), "非法 Boss 标识")
        self.target = f"@e[type=minecraft:{entity},x=0,y=-60,z=0,distance=..12,sort=nearest,limit=1]"
        if self.mct("status", "health")["isDead"]:
            self.mct("client", "respawn")
            self.mct("client", "wait-ready")
        height, width = self.box["height"], self.box["width"]
        distance = max(3., height*1.5, width*1.3)
        pitch = -math.degrees(math.atan2(height/2-1.62, distance))
        for cmd in ("time set noon", "weather clear", "gamerule minecraft:spawn_mobs false",
                    f"gamemode creative {player}", f"effect clear {player}",
                    f"effect give {player} minecraft:resistance 180 4 true",
                    f"tp {player} 0.0 -60.0 {distance:.3f} 180 {pitch:.2f}", "difficulty normal"):
            self.server(cmd)
        require(not any(e["type"] == "minecraft:item_display" for e in self.mct("entity", "list", "--radius", "16")["entities"]),
                "场地已有其他展示实体")
        # A knockback impulse can move even a resistant player. Mount the
        # observer on a marker, leaving the compiled skills untouched.
        self.server(f"minecraft:kill {self.seat}")
        self.server(f'minecraft:summon minecraft:armor_stand 0.0 -60.0 {distance:.3f} '
                    '{Marker:1b,Invisible:1b,NoGravity:1b,Invulnerable:1b,Tags:["tickstage_a12_camera"]}')
        self.seated = True
        self.server(f"minecraft:ride {player} mount {self.seat}", "mount")
        self.clear_ground("before")
        camera = self.mct("position", "get", name="camera")
        before = self.shot("before")
        self.server("mm debug 4")
        offset = len(self.paper_log.read())
        self.server(f"mm mobs spawn {boss} 1 world,0,-60,0", "spawn")
        self.summoned = True
        # Keep a fixed view and still allow the normal MythicMobs scheduler to cast.
        self.server(f"attribute {self.target} minecraft:movement_speed base set 0")
        query = self.server(f"data get entity {self.target} Health", "boss-health")
        require(any(re.search(r"has the following entity data: [1-9]\d*(?:\.\d+)?f", l) for l in query),
                "未查到存活的 Boss")
        trackers = self.server("meg health", "engine-health")
        require(any(re.search(r"data_tracker_\d+: [1-9]", l) for l in trackers), "ME 没有跟踪实体")
        entities = self.mct("entity", "list", "--radius", "16", name="client-entities")["entities"]
        displayed = [e for e in entities if e["type"] == "minecraft:item_display" and e["alive"]]
        require(displayed and not any(e["type"] == "minecraft:" + entity for e in entities),
                "客户端未显示模型或原版底座未隐藏")
        window = self.paper_log.read()[offset:].decode(errors="replace")
        require(f"Spawned 1x {boss}!" in window and
                re.search(r"Executing SkillMechanic CustomMechanic:ModelMechanic .*\(line: model\{mid=" +
                          re.escape(self.model) + r";i=true;h=true\} @self ~onSpawn\)", window), "缺少指定 Boss 的模型挂载证据")
        idle = [self.shot(f"idle-{n}") for n in range(3)]
        self.result["evidence"]["displays"] = len(displayed)

        definitions = read_skills(self.plugins / "MythicMobs/Skills")
        offset = len(self.paper_log.read())
        self.server(f"gamemode survival {player}")
        frames = []
        deadline = time.monotonic()+40
        while time.monotonic() < deadline:
            frames.append(self.shot(f"fight-{len(frames):02}"))
            window = self.paper_log.read()[offset:].decode(errors="replace")
            starts, states = trace(window, self.boss, self.model, self.clips)
            # Like A6, count a cast only when the generated Run/Release path
            # dispatches a concrete mechanic. A cast pose alone is not a release.
            proof = executed(window, definitions, set(starts))
            if len(frames) == 2 and not starts:
                self.server(f"damage {self.target} 1 minecraft:player_attack by {player}")
            if len(frames) >= 6 and len(proof) >= 2 and states:
                break
        self.server("mm debug 0")
        self.mct("events", "tail", "10", name="events")
        end = self.mct("position", "get", name="camera-end")
        require(all(abs(end[k] - camera[k]) < .02 for k in ("x", "y", "z", "yaw", "pitch")),
                "施法期间客户端机位发生变化，不能对比动作")
        require(len(proof) >= 2 and states, f"需要两个技能释放和动态 state，实测 {sorted(proof)} / {states}")
        # Server log timestamps have one-second precision. Both processes
        # share the same local clock, including across midnight.
        def during(path):
            t = path.stat().st_mtime
            local = time.localtime(t)
            now = local.tm_hour*3600 + local.tm_min*60 + local.tm_sec + t%1
            for at, _, length in states:
                h, m, s = map(int, at.split(":"))
                if (now - h*3600 - m*60 - s) % 86400 <= length + 1.15:
                    return True
            return False
        timed = list(filter(during, frames))
        require(timed, "没有落在 ME 施法动画播放窗口内的截图")
        report = visual(before, idle, timed)
        self.result["evidence"].update(casts=sorted(proof), mechanics=proof, states=states, visual=report)
        check_log(self.paper_log.read().decode(), self.ids)

    def cleanup_bench(self):
        if self.started:
            with self.step("回收测试实体，关闭测试台并保留日志"):
                try:
                    if self.seated or self.summoned:
                        require(self.pid() == self.live_pid, "测试台已更换，拒绝清理")
                    if self.seated:
                        self.server(f"minecraft:ride {self.player} dismount")
                        self.server(f"minecraft:kill {self.seat}")
                    if self.summoned:
                        self.server("mm debug 0")
                        self.server(f"minecraft:kill {self.target}")
                        self.server(f"effect clear {self.player}")
                        self.server("gamerule minecraft:spawn_mobs true")
                        self.server("difficulty peaceful")
                        self.clear_ground("after")
                finally:
                    self.down()
                    self.preserve("live")

    def run_all(self):
        self.summoned = False
        with self.step("联合编译并校验 MM 与 ME 交付物"):
            self.build()
        try:
            with self.step("验证模型注册和资源包，启动装有本次资源包的客户端"):
                self.start()
            with self.step("MM 召唤、实机待机和施法动画、两种独立技能"):
                self.exercise()
        except Exception as e:
            if self.started and not isinstance(e, InterruptedError):
                for f in (lambda: self.mct("events", "tail", "10", name="failure-events"), lambda: self.shot("failure")):
                    try:
                        f()
                    except Exception:
                        traceback.print_exc()
            raise
        finally:
            try:
                self.cleanup_bench()
            finally:
                if self.installed and not self.started:
                    (self.game / "options.txt").write_bytes(self.options)
                    temp = self.game / "resourcepacks" / PACK
                    if self.previous_pack is None:
                        temp.unlink(missing_ok=True)
                    else:
                        temp.write_bytes(self.previous_pack)
        check_log(read(self.work / "live-paper.log"), self.ids)


def main():
    check = ModelCheck()

    def stop(*_):
        raise InterruptedError("A12 中断")

    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, stop)
    try:
        check.run_all()
        check.result.update(status="pass", reason="MM 生成 Boss，客户端载入 ME 模型并显示待机和施法动画，至少两种技能已执行")
        return 0
    except BaseException as exc:
        traceback.print_exc()
        check.result["reason"] = str(exc).replace(str(REPO), ".")[:420]
        return 1
    finally:
        save(Path(os.environ["ACCEPT_RESULT"]), check.result)


if __name__ == "__main__":
    sys.exit(main())
