"""Use an isolated mct project. No other acceptance server or client is reused."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import time
import zipfile


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def pixels(path):
    return subprocess.check_output(["ffmpeg", "-v", "error", "-i", path, "-vf", "crop=iw/2:ih*0.7,scale=320:252",
                                    "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])


def changed(a, b):
    return sum(max(abs(x - y) for x, y in zip(a[i:i+3], b[i:i+3])) > 50 for i in range(0, len(a), 3))


def build_probe(root, server, plugin, run):
    # Use the public API on the supplied plugin's classpath, without vendoring it.
    with zipfile.ZipFile(plugin) as z:
        api, = (name.rsplit("/", 1)[0].replace("/", ".") for name in z.namelist()
                if name.endswith("/EmberEngineApi.class"))
    source = root / "A13Probe.java"
    source.write_text(Path(__file__).with_name("A13Probe.java.in").read_text().replace("@API@", api))
    cp = os.pathsep.join(map(str, [plugin, *(server / "libraries").rglob("*.jar")]))
    run("probe-build", "javac", "-proc:none", "--release", "21", "-cp", cp, source)
    with zipfile.ZipFile(server / "plugins/A13Probe.jar", "w") as z:
        z.write(root / "A13Probe.class", "A13Probe.class")
        z.writestr("plugin.yml", "name: A13Probe\nmain: A13Probe\nversion: '1'\napi-version: '1.21.11'\n"
                   "depend: [EmberEngine]\ncommands:\n  a13probe: {}\n")


def probe_target(dest, output, require):
    # Invalid acceptance inputs must fail even on a machine without game jars.
    from A13_material import bones
    model = os.getenv("TICKSTAGE_EMBER_MODEL", "prism_colossus")
    clip = os.getenv("TICKSTAGE_EMBER_CLIP", "cast")
    bone = os.getenv("TICKSTAGE_EMBER_BONE", "hand_r")
    require(model in output["models"], f"验收工程缺少实机模型 {model}")
    require(clip in output["models"][model]["animations"], f"实机模型 {model} 缺少动作 {clip}")
    bone = output["models"][model]["locators"].get(bone, bone)
    require(all(re.fullmatch(r"[a-zA-Z0-9_.-]+", x) for x in (model, clip, bone)), "实机夹具名称无效")
    blueprint = json.loads((dest / "blueprints" / f"{model}.bbmodel").read_text())
    require(any(a["name"] == clip for a in blueprint.get("animations", [])), f"实机蓝图 {model} 缺少动作 {clip}")
    require(bone in bones(blueprint).values(), f"实机蓝图 {model} 缺少骨骼或挂点 {bone}")
    return model, clip, bone


def live(repo, work, dest, output, run, require):
    model, clip, bone = probe_target(dest, output, require)
    cache = repo / "acceptance/.cache"
    paper, client = (Path(os.getenv(f"TICKSTAGE_EMBER_{kind}_JAR", "")) for kind in ("PAPER", "CLIENT"))
    dependencies = Path(os.getenv("TICKSTAGE_EMBER_MODS", str(client.parent)))
    mods = []
    for pattern in ("fabric-api-*.jar", "PlayerAnimationLibFabric-*.jar"):
        matches = [p for p in dependencies.glob(pattern) if not p.name.endswith("-sources.jar")]
        if len(matches) == 1:
            mods.extend(matches)
    missing = [f"TICKSTAGE_EMBER_{k}_JAR" for k, jar in [("PAPER", paper), ("CLIENT", client)] if not jar.is_file()]
    missing += [cmd for cmd in ("mct", "java", "javac", "ffmpeg") if not shutil.which(cmd)]
    if len(mods) != 2:
        missing.append("TICKSTAGE_EMBER_MODS 中唯一的 Fabric API 和 PlayerAnimationLibFabric")
    jars = list((cache / "paper").glob("paper-1.21.11-*.jar"))
    if not jars:
        missing.append("Paper 1.21.11 官方缓存及 .meta.json")
    if missing:
        return dict(verified=False, reason="缺少 " + "、".join(missing))
    jar = max(jars, key=lambda f: int(f.stem.rsplit("-", 1)[-1]))
    metadata = json.loads(Path(str(jar) + ".meta.json").read_text())
    require(digest(jar) == metadata["downloads"]["server:default"]["checksums"]["sha256"], "Paper 缓存校验失败")
    ports = [int(os.getenv("TICKSTAGE_" + k, d)) for k, d in (("BENCH_PORT", 39891), ("BENCH_WS_PORT", 39892))]
    require(ports[0] != ports[1] and all(1024 <= n <= 65535 for n in ports), "实机端口配置无效")
    # create_server permits a quick rerun during TCP TIME_WAIT on POSIX,
    # while an active listener still prevents the probe from starting.
    for port in ports:
        with socket.create_server(("127.0.0.1", port)):
            pass
    with tempfile.TemporaryDirectory(prefix="a13-", dir=cache) as folder:
        root = Path(folder)
        home = root / "mct-home"
        env = dict(os.environ, MCT_HOME=str(home), MCT_CACHE_DIR=str(home / "cache"))
        name, instance = "paper-a13-12111", "fabric-a13-12111"
        server = root / "run" / name
        game = home / "clients" / instance / "minecraft"

        def mct(label, *args):
            doc = json.loads(run(label, "mct", *args, cwd=root, env=env, timeout=260))
            require(doc["success"], f"mct {label} 失败")
            data = doc["data"]
            if "success" in data:
                require(data["success"], f"mct {label} 操作失败")
                return data["data"]
            return data

        def console(command):
            return "\n".join(mct("console", "server", "exec", command)["output"])

        def shot(label):
            path = work / f"{label}.png"
            mct(label, "screenshot", "--output", path)
            return pixels(path)

        mct("init", "init", "--name", "tickstage-a13")
        server.mkdir(parents=True)
        shutil.copyfile(jar, server / "paper.jar")
        mojang = os.getenv("TICKSTAGE_EMBER_MOJANG_JAR")
        if mojang:
            with zipfile.ZipFile(jar) as z:
                sha, _, filename = z.read("META-INF/download-context").decode().strip().split("\t")
            require(filename == "mojang_1.21.11.jar" and digest(Path(mojang)) == sha, "Mojang 缓存校验失败")
            (server / "cache").mkdir()
            shutil.copyfile(mojang, server / "cache" / filename)
        flat = {"biome": "minecraft:plains", "layers": [
            {"block": "minecraft:" + b, "height": h} for b, h in [("bedrock", 1), ("dirt", 2), ("grass_block", 1)]]}
        (server / "server.properties").write_text(
            f"server-ip=127.0.0.1\nserver-port={ports[0]}\nonline-mode=false\nenforce-secure-profile=false\n"
            f"level-type=minecraft:flat\ngenerator-settings={json.dumps(flat)}\nspawn-protection=0\n"
            "difficulty=peaceful\ngenerate-structures=false\nview-distance=5\nsimulation-distance=5\n")
        config = dict(project="tickstage-a13", defaultProfile="probe",
                      profiles={"probe": dict(servers=[name], clients=[instance])},
                      servers={name: dict(jar="paper.jar", jvmArgs=["-Xms400M", "-Xmx1200M", "-XX:ActiveProcessorCount=3"])},
                      timeout=dict(serverReady=180, clientReady=180, default=15))
        (root / "mct.json").write_text(json.dumps(config))
        runtime = home / "cache/client/runtime/1.21.11"
        seed = Path.home() / ".mct/cache/client/runtime/1.21.11"
        if seed.is_dir():
            shutil.copytree(seed, runtime)
        mct("create", "client", "create", instance, "--version", "1.21.11", "--loader", "fabric",
            "--account", "EmberProbe", "--ws-port", str(ports[1]), "--mute", "--width", "1280", "--height", "720")
        # The default mct profile can lag the minimum loader of the supplied mod.
        profiles = []
        for file in (runtime / "versions").glob("1.21.11-fabric*/1.21.11-fabric*.json"):
            version = file.stem.split("fabric")[-1]
            if re.fullmatch(r"\d+\.\d+\.\d+", version):
                profiles.append((tuple(map(int, version.split("."))), file.stem))
        if not profiles or max(profiles)[0] < (0, 19, 5):
            return dict(verified=False, reason="隔离运行时未找到 Fabric Loader >=0.19.5")
        instance_path = game.parent / "instance.json"
        settings = json.loads(instance_path.read_text())
        settings["launchArgs"][settings["launchArgs"].index("--version-id") + 1] = max(profiles)[1]
        instance_path.write_text(json.dumps(settings))
        for mod in (client, *mods):
            shutil.copy(mod, game / "mods")
        shutil.copytree(dest / "bundle", game / ".ember/packs")
        try:
            # Paper extracts its public compile classpath on first boot.
            mct("bootstrap", "server", "start", name, "--eula")
            mct("bootstrap-stop", "server", "stop", name)
            shutil.copy(paper, server / "plugins")
            shutil.copytree(dest / "bundle", server / "plugins/EmberEngine/assets")
            build_probe(root, server, paper, run)
            mct("start", "server", "start", name, "--eula")
            mct("launch", "client", "launch", instance, "--server", f"127.0.0.1:{ports[0]}", "--ws-port", str(ports[1]))
            ready = mct("ready", "client", "wait-ready", instance)
            require(ready["inWorld"], "客户端未进入世界")
            console("time set noon")
            console("weather clear")
            console("tp EmberProbe 0.5 -60 -1.5 0 -5")
            status = console("ember status")
            require(output["compiler"]["manifestSha256"][:12] in status and "1 / 1" in status,
                    "客户端未验证同一份资产清单")
            # Wait for the login toast and chat to leave the image.
            time.sleep(9)
            camera = mct("camera", "position", "get")
            bg = shot("background")
            attached = console(f"a13probe attach {model}")
            require(f"A13 attached {model} bones={output['models'][model]['bones']}" in attached, "挂载或骨骼数不符")
            before = console(f"a13probe pose {bone}")
            idle = shot("idle")
            require("A13 playing " + clip in console(f"a13probe play {clip}"), "动作未播放")
            # Capture the held end pose of the probe's cast clip.
            time.sleep(1.6)
            after = console(f"a13probe pose {bone}")
            cast = shot("cast")
            require(mct("camera-end", "position", "get") == camera, "实机机位发生变化")
            def pose(line):
                match = re.search(r"A13 pose .*modelX=([^,]+), modelY=([^,]+), modelZ=([^,]+)", line)
                require(match, "未读到模型挂点坐标")
                return [float(v) for v in match.groups()]

            before, after = pose(before), pose(after)
            require(max(abs(a-b) for a, b in zip(before, after)) > 2, "挂点没有跟随动画")
            visible, moved = changed(bg, idle), changed(idle, cast)
            require(visible > 1200 and moved > 450, f"画面变化不足，模型 {visible}，动作 {moved}")
            require("A13 cleared" in console("a13probe clear"), "实机夹具未清理")
            screenshots = ["background.png", "idle.png", "cast.png"]
            if not os.getenv("ACCEPT_PROJECT"):
                ward = output["fxModels"]["fx.prism_shatter"]
                require(f"A13 attached {ward}" in console(f"a13probe attach {ward}"), "特效挂载失败")
                require("A13 playing idle" in console("a13probe play idle"), "特效动作未播放")
                require("A13 pose " in console("a13probe pose shard_0_tip"), "特效挂点不可用")
                require(changed(bg, shot("ward")) > 450, "特效不可见")
                screenshots.append("ward.png")
                require("A13 cleared" in console("a13probe clear"), "特效未清理")
        except Exception:
            if (game / "logs/latest.log").is_file():
                for cmd in [("events", "tail"), ("screenshot", "--output", work / "failure.png")]:
                    subprocess.run(["mct", *cmd], cwd=root, env=env, timeout=15, capture_output=True)
            raise
        finally:
            require(mct("shutdown", "down")["allClean"], "mct 清理失败")
            for label, directory in (("server", server), ("client", game)):
                path = directory / "logs/latest.log"
                if path.is_file():
                    shutil.copyfile(path, work / f"{label}.log")
        for label in ("server", "client"):
            text = (work / f"{label}.log").read_text()
            require(re.search("emberengine", text, re.I), f"{label} 未加载 EmberEngine")
            require(not re.search(r"/(?:WARN|ERROR|SEVERE)\].*(?:EmberEngine|A13Probe|manifest_mismatch)", text, re.I),
                    f"{label} 出现 Ember 错误，见 {label}.log")
        return dict(verified=True, model=model, clip=clip, bone=bone, visiblePixels=visible,
                    changedPixels=moved, loader=max(profiles)[1], screenshots=screenshots,
                    poseBefore=before, poseAfter=after)
