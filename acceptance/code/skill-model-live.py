"""Run from the checkout with the local build env and TICKSTAGE_COMPILE_BIN
pointing at this build. python3 acceptance/code/skill-model-live.py
Uses the same isolated Paper bench, local plugin jars and prerequisites as A12.
"""
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import traceback
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "acceptance/checks"))
import A12_live as live
from live import HOME, SERVER
from live_project import load, require, save

# No shared client, observer world, or implicit port fallback.
live.PORTS = {"PORT": 39741, "WS_PORT": 39742}
live.PACK = "skill-model.zip"
CLIENT = "fabric-tickstage-n2-12111"
NAME = "TsModelFx"


class SkillCheck(live.ModelCheck):
    def __init__(self):
        root = ROOT / "out/skill-model"
        root.mkdir(parents=True, exist_ok=True)
        os.environ.update(ACCEPT_WORK=tempfile.mkdtemp(dir=root),
                          TICKSTAGE_BENCH_CLIENT=CLIENT, TICKSTAGE_BENCH_ACCOUNT=NAME,
                          TICKSTAGE_BENCH_MCT_HOME=str(ROOT / "acceptance/.cache/mct-home"))
        super().__init__()
        self.id = "skill-model"
        self.observer = SERVER / "world/datapacks/ts_skill_probe"
        print(self.work, flush=True)

    def build(self):
        self.jars = [live.jar("MM", "*[Mm]ythic[Mm]obs*.jar"), live.jar("ME", "*[Mm]odel[Ee]ngine*.jar")]
        project = self.work / "author"
        self.run(ROOT / "stage", "init", project)
        entry = project / "src/main.ts"
        shutil.copyfile(Path(__file__).with_name("skill-model.ts"), entry)
        product = self.work / "product.json"
        self.run(ROOT / "stage", "make", entry, "--check", "--repro", "--targets",
                 "mythicmobs,modelengine", "--emit", output=product)
        result = load(product)
        require(result["rebuilt"] and result["delivery"]["verification"]["ok"], "交付物未校验")
        dist = Path(result["delivery"]["delivery"]) / "sunrise"
        self.plugins = self.work / "plugins"
        shutil.copytree(dist / "modelengine/plugins", self.plugins)
        for folder in ("Mobs", "Skills"):
            shutil.copytree(dist / "mythicmobs" / folder, self.plugins / "MythicMobs" / folder)
        dialogs = self.plugins / "MythicMobs/dialogs"
        dialogs.mkdir()
        (dialogs / "ExampleDialogs.yml").write_text("# No example dialogs\n")
        self.ids = {"tsfx_sun", "beacon"}
        self.sequences = {}

    def launch(self, *flags):
        if not flags and (HOME / "build/jars/studio-fx-player-0.1.0.jar").exists():
            flags = ("--no-build",)
        return super().launch(*flags)

    def install_observer(self):
        # Record only changes. No clocks, entities or skills in the delivery
        # are modified by this vanilla data pack.
        self.observer.mkdir(parents=True)
        self.owns_observer = True
        save(self.observer / "pack.mcmeta", {"pack": {"description": "Skill test observer",
                                                       "min_format": 88, "max_format": 110}})
        base = self.observer / "data/ts_skill_probe/function"
        base.mkdir(parents=True)
        (base / "cast.mcfunction").write_text(f"gamemode survival {NAME}\n")
        (base / "finish.mcfunction").write_text("scoreboard players set #run ts_probe 0\n")
        (base / "watch.mcfunction").write_text("""execute store result score #count ts_probe if entity @e[type=armor_stand,distance=..20]
execute unless score #count ts_probe = #last ts_probe run function ts_skill_probe:change
execute if score #run ts_probe matches 1 run schedule function ts_skill_probe:watch 1t replace
""".replace("distance=..20", "x=0,y=-60,z=0,distance=..20"))
        (base / "change.mcfunction").write_text("""scoreboard players operation #last ts_probe = #count ts_probe
execute store result storage ts_skill_probe:log sample.t int 1 run time query gametime
execute store result storage ts_skill_probe:log sample.n int 1 run scoreboard players get #count ts_probe
data modify storage ts_skill_probe:log sample.positions set value []
execute as @e[type=armor_stand,x=0,y=-60,z=0,distance=..20] run data modify storage ts_skill_probe:log sample.positions append from entity @s Pos
data modify storage ts_skill_probe:log changes append from storage ts_skill_probe:log sample
""")

    def displays(self, name):
        entities = self.mct("entity", "list", "--radius", "16", name=name)["entities"]
        require(not any(e["type"] in ("minecraft:armor_stand", "minecraft:husk") for e in entities),
                "客户端出现原版载体")
        return [e for e in entities if e["type"] == "minecraft:item_display" and e["alive"]]

    def start_cast(self, name):
        self.server(f"gamemode creative {NAME}")
        self.target = "@e[type=husk,x=0,y=-60,z=0,distance=..3]"
        self.summoned = True
        self.server("mm mobs spawn TS_keeper 1 world,0,-60,0")
        self.shot(name + "-idle")
        self.idle = self.displays(name + "-base")
        require(self.idle, "未显示角色本体")
        self.server("data modify storage ts_skill_probe:log changes set value []")
        self.server("scoreboard players set #last ts_probe 0")
        self.server("scoreboard players set #run ts_probe 1")
        self.server("function ts_skill_probe:watch")
        offset = len(self.paper_log.read())
        if name == "film":
            self.server("schedule function ts_skill_probe:cast 60t replace")
            return offset
        self.server(f"gamemode survival {NAME}")
        deadline = time.monotonic() + 8
        while b"Calling MythicMobSpawnEvent for TS_Fx_sun " not in self.paper_log.read()[offset:]:
            require(time.monotonic() < deadline, "未生成特效")
            time.sleep(.04)
        return offset

    def transitions(self, name):
        self.server("scoreboard players set #run ts_probe 0")
        lines = self.server("data get storage ts_skill_probe:log changes", name + "-ticks")
        snbt, = [l[l.index("[{"):] for l in lines if "[{" in l and "ts_skill_probe:log" in l]
        data = json.loads(re.sub(r'(?<=\d)d\b', '', re.sub(r'\b(t|n|positions):', r'"\1":', snbt)))
        save(self.work / (name + ".json"), data)
        for row in data:
            require(row["positions"] == [[0, -57, 0]] * row["n"], "载体偏离施法者上方 3 格")
        return data

    def exercise(self):
        for cmd in ("time set noon", "weather clear", "gamerule minecraft:spawn_mobs false",
                    f"gamemode creative {NAME}", f"tp {NAME} 0.0 -60.0 7.5 180 -8", "difficulty normal",
                    "scoreboard objectives add ts_probe dummy", "mm debug 4"):
            self.server(cmd)
        require(not self.displays("empty"), "隔离场地已有展示实体")
        offset = self.start_cast("normal")
        self.shot("cast")
        deadline = time.monotonic() + 6
        while self.paper_log.read()[offset:].count(b"Calling MythicMobSpawnEvent for TS_Fx_sun ") < 2:
            require(time.monotonic() < deadline, "未生成第二个独立特效")
            time.sleep(.04)
        require(len(self.displays("overlap")) > len(self.idle), "未出现独立展示实体")
        self.shot("rise")
        self.shot("second")
        deadline = time.monotonic() + 10
        while self.paper_log.read()[offset:].count(b"(line: remove @self)") < 2:
            require(time.monotonic() < deadline, "未回收载体")
            time.sleep(.05)
        self.shot("expired")
        require(len(self.displays("remaining")) == len(self.idle), "到期后显示数量有误")
        rows = self.transitions("normal")
        require([r["n"] for r in rows] == [1, 2, 1, 0], "施法、释放或独立回收错误")
        ticks = [r["t"] - rows[0]["t"] for r in rows]
        require(all(abs(t - i * 40) <= 2 for i, t in enumerate(ticks)), f"时序有误 {ticks}")
        self.server("kill @e[type=husk,x=0,y=-60,z=0,distance=..3]")
        self.start_cast("death")
        self.server("kill @e[type=husk,x=0,y=-60,z=0,distance=..3]")
        self.shot("after-death")
        require(not self.displays("death-clean"), "死亡后仍有模型")
        # Observe past the delayed release even if the test host stalls.
        self.server("schedule function ts_skill_probe:finish 45t replace")
        deadline = time.monotonic() + 12
        while True:
            reply = self.server("scoreboard players get #run ts_probe")
            if any(re.search(r"#run has 0 ", line) for line in reply):
                break
            require(time.monotonic() < deadline, "死亡后未观察完整释放窗口")
            time.sleep(.2)
        rows = self.transitions("death")
        require([r["n"] for r in rows] == [1, 0] and rows[1]["t"] - rows[0]["t"] < 40,
                "死亡时没有清除首个载体，或延时释放仍然执行")
        self.result["evidence"].update(normalTicks=ticks, deathTicks=rows[1]["t"]-rows[0]["t"])
        self.record_cast()
        self.server("mm debug 0")

    def record_cast(self):
        # FFmpeg joins the client process group. Keep all guarded commands
        # outside recording, and let the dedicated client finish automatically.
        status = self.mct("record", "status", name="before-recording")
        require(status["supported"] and status["state"] != "recording", "录制不可用")
        width, height = status["sourceWidth"], status["sourceHeight"]
        self.start_cast("film")
        folder = self.game / "recordings"
        old = set(folder.rglob("*.mp4"))
        self.mct("record", "start", "skill-fx", "--width", str(width), "--height", str(height),
                 "--fps", "30", "--max-duration", "11")
        env = dict(self.env, MCT_HOME=self.env["TICKSTAGE_BENCH_MCT_HOME"])
        def recording(command):
            raw = subprocess.check_output(["mct", "--project", HOME, "record", command,
                                           "--client", CLIENT], env=env, timeout=35)
            body = json.loads(raw)["data"]
            return body.get("data", body)
        deadline = time.monotonic() + 35
        try:
            while True:
                state = recording("status")
                if state.get("finalized"):
                    break
                require(time.monotonic() < deadline, "录像未完成")
                time.sleep(.5)
        finally:
            if recording("status")["state"] == "recording":
                recording("stop")
        require(state["state"] == "stopped" and state["finalized"], "录制未正常结束")
        save(self.work / "recording.json", state)
        movie, = set(folder.rglob("*.mp4")) - old
        require(movie.resolve() == Path(state["outputPath"]).resolve(), "录制文件与回执不符")
        dest = self.work / "skill-fx.mp4"
        shutil.copyfile(movie, dest)
        self.evidence("film", dest)
        rows = self.transitions("film")
        require([r["n"] for r in rows] == [1, 2, 1, 0], "录像场次未完成两次触发与回收")
        require(len(self.displays("film-end")) == len(self.idle), "录像结束仍有特效残留")
        # Check the orange model in the upper central region against the two
        # blue idle frames. A passing entity counter alone cannot prove playback.
        raw = subprocess.check_output(["ffmpeg", "-v", "error", "-i", dest, "-vf",
            "fps=10,scale=320:180,crop=120:84:100:6", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        size = 120*84*3
        centers = []
        for i in range(0, len(raw), size):
            frame = raw[i:i+size]
            ys = [j//360 for j in range(0, len(frame), 3) if frame[j] > 130
                  and frame[j] > frame[j+1]*1.25 and frame[j+1] > frame[j+2]*1.5]
            centers.append(sum(ys)/len(ys) if len(ys) >= 12 else None)
        active = [v for v in centers if v is not None]
        save(self.work / "film-centers.json", centers)
        # Smaller image Y is higher. Both the leading and trailing portions
        # should show upward motion while only a single flare is visible.
        from statistics import median
        require(len(centers) >= 95 and len(active) >= 40
                and median(active[:5]) - median(active[12:17]) > 4
                and median(active[-17:-12]) - median(active[-5:]) > 4
                and all(v is None for v in centers[:5] + centers[-5:]),
                "未看到独立升起和消失的技能模型")
        self.result["evidence"]["visibleFrames10Hz"] = len(active)


def main():
    check = SkillCheck()
    def stop(*_):
        raise InterruptedError("技能特效检查中断")
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, stop)
    try:
        require(not (HOME / "state.env").exists(), "已有测试台记录")
        check.owns_observer = False
        check.install_observer()
        check.run_all()
        check.result.update(status="pass", reason="独立播放、重叠、定时回收与施法者死亡检查通过")
        return 0
    except Exception as exc:
        check.result["reason"] = str(exc)
        traceback.print_exc()
        return 1
    finally:
        if getattr(check, "owns_observer", False) and not (HOME / "state.env").exists():
            shutil.rmtree(check.observer)
        save(check.work / "result.json", check.result)


if __name__ == "__main__":
    sys.exit(main())
