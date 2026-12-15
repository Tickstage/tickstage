"""Explicit final acceptance only. Imported lazily after the CLI opt-in."""
from __future__ import annotations

import json
import os
import re
import shutil
import socket
import sys
import subprocess
import tempfile
import time
from pathlib import Path
from zipfile import ZipFile

from PIL import Image

from evidence import MC, check_sample, read, require, sha, write

HERE = Path(__file__).resolve().parent
JAVA = HERE / "java"
LOADER = "0.19.2"
PILOT = "0.10.1"
VERSION = f"{MC}-fabric{LOADER}"
MOD = f"mct-client-mod-fabric-{MC}.jar"


def classpath(folder):
    return os.pathsep.join(str(p) for p in sorted(folder.rglob("*.jar")))


def package(classes, output, entries):
    with ZipFile(output, "x") as jar:
        for path in sorted(classes.rglob("*.class")):
            jar.write(path, path.relative_to(classes))
        for name, data in entries.items():
            jar.writestr(name, data if isinstance(data, str) else json.dumps(data))


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def bind_inputs(args):
    # No implicit paths, installation, or licence acceptance.
    runtime, cache = args.paper_runtime.resolve(), args.client_cache.resolve()
    eula = runtime / "eula.txt"
    require(eula.is_file() and re.findall(r"(?im)^\s*eula\s*=\s*(\S+)", eula.read_text()) == ["true"],
            "仅接受同版 Paper 已同意的 eula.txt")
    require((runtime / "paper.jar").is_file() and (runtime / "versions" / MC).is_dir()
            and (runtime / "cache").is_dir() and (runtime / "libraries").is_dir(), "需要完整本地 Paper 1.21.11 运行时")
    with ZipFile(args.plugin) as plugin:
        require(re.search(rb"(?m)^name:\s*StudioFxPlayer\s*$", plugin.read("plugin.yml")),
                "需要正式 StudioFxPlayer JAR")
    client = cache / "client" / "runtime" / MC
    game = client / "versions" / MC / (MC + ".jar")
    bridge = cache / "mod" / MOD
    require((client / (".ready-" + VERSION)).is_file() and
            (client / "versions" / VERSION / (VERSION + ".json")).is_file()
            and (client / "assets" / "objects").is_dir(), "需要已准备好的本地 MC Pilot 缓存")
    with ZipFile(game) as vanilla, ZipFile(bridge) as pilot:
        require(json.loads(vanilla.read("version.json"))["id"] == MC and
                json.loads(pilot.read("fabric.mod.json"))["version"] == PILOT, "本地游戏或 MC Pilot 版本不符")
    return {
        "pluginSha256": sha(args.plugin), "paperSha256": sha(runtime / "paper.jar"),
        "clientSha256": sha(game), "mcPilotSha256": sha(bridge), "fabricLoader": LOADER,
        "programSha256": program_hash(),
    }


def program_hash():
    import hashlib
    h = hashlib.sha256()
    for file in sorted([*JAVA.glob("*.java"), *HERE.glob("*.py")]):
        h.update(file.name.encode() + bytes.fromhex(sha(file)))
    return h.hexdigest()


class Acceptance:
    def __init__(self, args, doc):
        self.args, self.doc = args, doc
        self.view = doc["profile"]
        self.id = doc["runId"]
        self.server_name = "paper-final-" + self.id[:12]
        self.client_name = "fabric-tickstage-final-" + self.id[:12]
        self.account = "Ts" + self.id[:12]
        root = HERE.parents[1] / "out"
        root.mkdir(exist_ok=True)
        # Keep each private runtime alongside its evidence inside ignored out/.
        parent = args.out.resolve().parent
        if parent.is_relative_to(root.resolve()):
            root = parent
        self.work = Path(tempfile.mkdtemp(prefix="final-" + self.id[:12] + "-", dir=root))
        self.server = self.work / "run" / self.server_name
        home = self.work / "pilot"
        self.game = home / "clients" / self.client_name / "minecraft"
        self.cache = home / "cache"
        self.env = dict(os.environ, MCT_HOME=str(home), MCT_CACHE_DIR=str(self.cache))
        self.java = shutil.which("java")
        self.started = []

    def run(self, *argv, timeout=90):
        result = subprocess.run(list(map(str, argv)), cwd=self.work, env=self.env, stdin=subprocess.DEVNULL,
                                text=True, capture_output=True, timeout=timeout)
        if result.returncode:
            with (self.work / "diagnostics.log").open("a") as file:
                file.write(result.stdout + result.stderr)
            raise RuntimeError(f"{Path(argv[0]).name} 执行失败，详见本次隔离目录的 diagnostics.log")
        return result.stdout

    def mct(self, *argv, timeout=90):
        response = json.loads(self.run("mct", *argv, timeout=timeout))
        require(response.get("success") is True, "MC Pilot 命令失败")
        return response["data"]

    def prepare(self, archive, playback):
        require(self.java and shutil.which("javac") and shutil.which("mct"), "需自备 JDK 21 和 MC Pilot")
        runtime = self.doc["runtime"]
        runtime["pilotCli"] = self.run("mct", "--cli-version").strip()
        require(runtime["pilotCli"] == "0.20.2", "本验收工具仅针对 MC Pilot 0.20.2")
        self.mct("init", "--name", self.server_name)
        write(self.work / "mct.json", {
            "project": self.server_name, "defaultProfile": "final",
            "profiles": {"final": {"servers": [self.server_name], "clients": [self.client_name]}},
            "servers": {self.server_name: {"java": self.java, "jar": "paper.jar",
                                         "jvmArgs": ["-Xmx1200m", "-XX:ActiveProcessorCount=3"]}},
        })
        info = self.mct("info")
        require(Path(info["projectRootDir"]).resolve() == self.work
                and Path(info["globalStateDir"]).resolve() == self.work / "pilot" / "state"
                and info["activeProfile"] == {"servers": [self.server_name], "clients": [self.client_name]},
                "MC Pilot 隔离工程不匹配")
        self.server.mkdir()
        port = free_port()
        self.port = port
        for name in ("paper.jar", "eula.txt"):
            shutil.copyfile(self.args.paper_runtime / name, self.server / name)
        for name in ("libraries", "cache", "versions"):
            shutil.copytree(self.args.paper_runtime / name, self.server / name)
        require(sha(self.server / "paper.jar") == runtime["paperSha256"], "Paper 文件变化")
        generator = {"biome": "minecraft:plains", "layers": [
            {"block": "minecraft:bedrock", "height": 1},
            {"block": "minecraft:stone", "height": 62},
            {"block": "minecraft:stone_bricks", "height": 1},
        ], "structures": {"structures": {}}}
        properties = {"server-ip": "127.0.0.1", "server-port": port, "online-mode": "false",
                      "enforce-secure-profile": "false", "enable-rcon": "false", "enable-query": "false",
                      "gamemode": "spectator", "difficulty": "peaceful", "generate-structures": "false",
                      "level-type": "minecraft:flat", "level-seed": 317021, "max-players": 1,
                      "view-distance": 6, "simulation-distance": 4, "spawn-protection": 0,
                      "generator-settings": json.dumps(generator, separators=(",", ":"))}
        (self.server / "server.properties").write_text("".join(f"{k}={v}\n" for k, v in properties.items()))
        plugins = self.server / "plugins"
        data = plugins / "StudioFxPlayer"
        (data / "effects").mkdir(parents=True)
        plugin = plugins / "StudioFxPlayer.jar"
        installed = data / "effects" / (self.view["effect"] + ".fxp.json")
        shutil.copyfile(self.args.plugin, plugin)
        shutil.copyfile(playback, installed)
        require(sha(plugin) == runtime["pluginSha256"] and sha(installed) == self.view["playbackSha256"],
                "安装的播放器或播放文件与输入不符")
        (data / "config.yml").write_text("resource-pack:\n  enforce-match: true\n  sha1: '" +
                                          self.doc["bundle"]["packSha1"] + "'\n")
        self.client_runtime = self.cache / "client" / "runtime" / MC
        shutil.copytree(self.args.client_cache / "client" / "runtime" / MC, self.client_runtime)
        (self.cache / "mod").mkdir()
        shutil.copyfile(self.args.client_cache / "mod" / MOD, self.cache / "mod" / MOD)
        self.mct("server", "status", self.server_name)
        require(not self.mct("client", "list")["clients"], "隔离客户端目录非空")
        # MC Pilot accepts logical window dimensions. Probe still validates the
        # native attachment size exactly, and never rescales game frames.
        scale = 1
        if sys.platform == "darwin":
            scale = int(self.run("/usr/bin/osascript", "-l", "JavaScript", "-e",
                                 'ObjC.import("AppKit"); $.NSScreen.mainScreen.backingScaleFactor').strip())
        require(scale >= 1 and all(n % scale == 0 for n in self.view["size"]),
                "机位像素尺寸不适用于当前显示器的缩放比例")
        runtime["windowScale"] = scale
        ws_port = free_port()
        while ws_port == port:
            ws_port = free_port()
        runtime.update(serverPort=port, clientPort=ws_port)
        created = self.mct("client", "create", self.client_name, "--version", MC, "--loader", "fabric",
                           "--mute", "--account", self.account, "--java", self.java, "--ws-port", ws_port,
                           "--width", self.view["size"][0] // scale, "--height", self.view["size"][1] // scale)
        require(Path(created["modsDir"]).resolve() == self.game / "mods"
                and Path(created["runtimeRootDir"]).resolve() == self.client_runtime
                and created["runtimeVersionId"] == VERSION, "客户端不在指定隔离目录或加载器版本不符")
        runtime["clientJava"] = created["javaVersion"]
        self.build(plugin)
        (self.game / "resourcepacks").mkdir(exist_ok=True)
        pack = self.game / "resourcepacks" / "tickstage.zip"
        shutil.copyfile(archive, pack)
        require(sha(pack) == self.view["packSha256"], "安装的资源包与离线渲染不一致")
        (self.game / "options.txt").write_text(
            'resourcePacks:["vanilla","file/tickstage.zip"]\nrenderDistance:6\nsimulationDistance:5\n'
            'enableVsync:false\nmaxFps:120\npauseOnLostFocus:false\nfullscreen:false\n')
        ticks = [f["tick"] for f in self.view["frames"]]
        shot = {**self.view, "runId": self.id, "account": self.account,
                "packSha1": self.doc["bundle"]["packSha1"], "ticks": ticks, "lastTick": int(ticks[-1])}
        for folder in [self.game, self.server]:
            write(folder / "shot.json", shot)

    def build(self, plugin):
        client = self.client_runtime
        game = client / "versions" / MC / (MC + ".jar")
        runtime = self.doc["runtime"]
        require(sha(game) == runtime["clientSha256"] and sha(self.cache / "mod" / MOD) == runtime["mcPilotSha256"],
                "运行时与指定本地缓存不匹配")
        cp = classpath(client / "libraries")
        local = self.work / "compile-only.jar"
        self.run(self.java, "-Xmx768m", "-XX:ActiveProcessorCount=4", "-cp", cp,
                 JAVA / "LocalClasspath.java", game, local)
        probe_classes = self.work / "probe"
        director_classes = self.work / "director"
        javac = ["javac", "--release", "21", "-proc:none", "-classpath"]
        self.run(*javac, str(local) + os.pathsep + cp, "-d", probe_classes, JAVA / "Probe.java", JAVA / "Hooks.java")
        self.run(*javac, str(plugin) + os.pathsep + classpath(self.server / "libraries"),
                 "-d", director_classes, JAVA / "Director.java")
        probe = self.game / "mods" / "acceptance.jar"
        director = self.server / "plugins" / "Acceptance.jar"
        package(probe_classes, probe, {
            "fabric.mod.json": {"schemaVersion": 1, "id": "tickstage_acceptance", "version": "1.0.0",
                                "environment": "client", "depends": {"minecraft": MC},
                                "mixins": ["acceptance.mixins.json"]},
            "acceptance.mixins.json": {
                "required": True, "package": "studio.acceptance.mixin", "compatibilityLevel": "JAVA_21",
                "client": ["HiddenWindow", "Mouse", "Client", "Camera", "FieldOfView", "TickMarker",
                           "Packets", "Clock", "Framebuffer"], "injectors": {"defaultRequire": 1}},
        })
        package(director_classes, director, {
            "plugin.yml": "name: Acceptance\nmain: studio.acceptance.Director\nversion: 1.0.0\n"
                          "api-version: '1.21.11'\ndepend: [StudioFxPlayer]\n",
        })
        runtime.update(probeSha256=sha(probe), directorSha256=sha(director),
                       serverPropertiesSha256=sha(self.server / "server.properties"))

    def wait(self, file, timeout):
        until = time.monotonic() + timeout
        while not file.is_file():
            require(not (self.server / "director.error").exists(), "测试场地或播放状态异常")
            require(time.monotonic() < until, "等待游戏标记或帧超时")
            time.sleep(0.05)

    def collect(self):
        self.started.append(("server", self.server_name))
        self.mct("server", "start", self.server_name, "--timeout", 90, timeout=110)
        require(not (self.server / "director.error").exists(), "测试服初始化异常")
        self.started.append(("client", self.client_name))
        self.mct("client", "launch", self.client_name, "--mute", "--server", f"127.0.0.1:{self.port}")
        self.mct("client", "wait-ready", self.client_name, "--timeout", 90, timeout=105)
        self.wait(self.game / "ready", 30)
        require((self.game / "ready").read_text() == self.id, "客户端来源异常")
        self.doc["state"] = "capturing"
        out = self.args.out
        write(out / "status.json", self.doc)
        (self.server / "armed").touch(exist_ok=False)
        self.wait(self.server / "server.json", 10)
        self.doc["server"] = read(self.server / "server.json")
        width, height = self.view["size"]
        previous = 0
        for index, frame in enumerate(self.view["frames"]):
            tick = frame["tick"]
            metadata = self.game / f"{index}.json"
            self.wait(metadata, 15 + (tick - previous) / 10)
            sample = read(metadata)
            check_sample(sample, self.view, tick, self.id)
            require(sample["startTick"] == self.doc["server"]["startTick"], "服务端播放起点不一致")
            raw = (self.game / f"{index}.rgba").read_bytes()
            require(len(raw) == width * height * 4, "帧缓冲大小错误")
            image = Image.frombytes("RGBA", (width, height), raw, "raw", "RGBA", 0, -1).convert("RGB")
            name = f"frames/game-{index:04d}.png"
            image.save(out / name, compress_level=2)
            self.doc["frames"].append({"path": name, "tick": tick, "width": width, "height": height,
                                       "sample": sample, "sha256": sha(out / name)})
            write(out / "status.json", self.doc)
            previous = tick

    def diagnostics(self):
        if not self.started:
            return
        for argv in (["server", "status", self.server_name], ["events", "tail", 12, "--client", self.client_name],
                     ["screenshot", "--client", self.client_name, "--output", self.work / "failure.png",
                      "--timeout", 3, "--retries", 0]):
            try:
                write(self.work / (argv[0] + "-diagnostics.json"), self.mct(*argv, timeout=6))
            except Exception:
                pass  # Preserve original failure and still try both scoped stops.

    def stop(self):
        failures = []
        for kind, name in reversed(self.started):
            try:
                response = self.mct(kind, "stop", name, timeout=45)
                require(response.get("stopped") is not False, "停机结果未确认")
            except Exception:
                failures.append(kind)
        self.doc["cleanup"] = {"stopped": not failures, "unconfirmed": failures}
        require(not failures, "部分本次实例未确认停机，请检查独立工程")
