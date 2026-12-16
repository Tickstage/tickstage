"""A3 / A4. All game operations go through the checkout-local, guarded bench."""
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
import traceback
from contextlib import contextmanager
from pathlib import Path

from live_assert import check_outcomes, compare, fields, health, inventory, live_events, residue, rewards, validate_inputs
from live_project import change_damage, inspect_bundle, load, make_project, read, require, save, sha

REPO = Path(__file__).resolve().parents[2]
BENCH = REPO / "acceptance/bench/bench.sh"
HOME = REPO / "out/acceptance/bench"
SERVER = HOME / "run/paper-12111"
PLUGINS = SERVER / "plugins"
CORE = HOME / "build/jars/studio-combat-core-1.0.0.jar"
GOLD = "cef5ebfe7646514d"


class Check:
    def __init__(self, name):
        self.id = name
        self.work = Path(os.environ["ACCEPT_WORK"]).resolve()
        self.work.mkdir(exist_ok=True, parents=True)
        self.out = self.work
        self.result = {"status": "fail", "reason": "中断", "steps": [], "evidence": {}}
        self.started = False
        self.number = 0
        self.env = dict(os.environ, CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0",
                        CARGO_TARGET_DIR=str(REPO / "target"))
        for key, value in {"PORT": "39631", "WS_PORT": "39632", "CLIENT": "fabric-tickstage-a34",
                           "MCT_HOME": str(REPO / "acceptance/.cache/mct-home"), "ACCOUNT": "TsBench"}.items():
            self.env.setdefault("TICKSTAGE_BENCH_" + key, value)
        self.player = self.env["TICKSTAGE_BENCH_ACCOUNT"]
        game_home = Path(self.env["TICKSTAGE_BENCH_MCT_HOME"]).resolve()
        self.env["TICKSTAGE_BENCH_MCT_HOME"] = str(game_home)
        self.game = game_home / "clients" / self.env["TICKSTAGE_BENCH_CLIENT"] / "minecraft"
        self.evidence("commands", self.work / "commands.log")

    def evidence(self, key, path):
        self.result["evidence"][key] = os.path.relpath(path, REPO)

    @contextmanager
    def step(self, name):
        print(f"[{self.id}] {name}", flush=True)
        row = {"name": name, "status": "fail"}
        self.result["steps"].append(row)
        start = time.monotonic()
        try:
            yield row
            row["status"] = "pass"
        finally:
            row["seconds"] = round(time.monotonic() - start, 2)

    def run(self, *args, output=None):
        with (self.work / "commands.log").open("a") as log:
            cmd = list(map(str, args))
            print(time.strftime("%H:%M:%S"), *cmd, file=log, flush=True)
            with subprocess.Popen(cmd, env=self.env, cwd=REPO, stdout=subprocess.PIPE, stderr=log, text=True) as proc:
                try:
                    stdout, _ = proc.communicate()
                except (InterruptedError, KeyboardInterrupt):
                    # Give bench.sh its EXIT trap instead of killing the guard.
                    if proc.poll() is None:
                        proc.terminate()
                    proc.communicate()
                    raise
            if output:
                output.write_text(stdout)
            if proc.returncode or not output:
                print(stdout[:1800], file=log)
            require(proc.returncode == 0, f"{Path(cmd[0]).name} {cmd[1]} 失败，退出码 {proc.returncode}，见 commands.log")
            return stdout

    def mct(self, *args, name=None):
        self.number += 1
        name = name or f"{self.number:03}-{args[0]}"
        path = self.out / f"{name}.json"
        doc = json.loads(self.run(BENCH, "mct", *args, output=path))
        require(doc["success"] is True and doc["data"].get("success", True) is True, f"mct 操作失败 {path.name}")
        return doc["data"].get("data", doc["data"])

    def server(self, cmd, name=None):
        reply = self.mct("server", "exec", cmd, name=name)
        require(reply["command"] == cmd, "控制台命令回执不匹配")
        return reply["output"]

    def shot(self, name):
        path = self.out / f"{name}.png"
        self.mct("screenshot", "--output", path, name=name)
        require(path.stat().st_size > 1000, "客户端截图不存在或为空")
        self.evidence(f"{self.out.name}/{name}", path)
        return path

    def build(self):
        custom = os.environ.get("ACCEPT_PROJECT")
        self.source = self.work / "project"
        require(custom != "", "ACCEPT_PROJECT 不能为空")
        self.case = make_project(Path(custom) if custom else REPO / "examples/projects/prism-choir",
                                 self.source, custom is None)
        self.scenario = self.case["project"] + ":accept_live"
        save(self.work / "case.json", self.case)
        self.evidence("project", self.work / "case.json")
        self.run("cargo", "build", "--offline", "--locked", "--bin", "tickstage-compile")
        if custom:
            self.run(REPO / "target/debug/tickstage-compile", "check", Path(custom).resolve(),
                     "--targets", "studio-combat", output=self.work / "input-check.json")
        if self.id == "A3":
            self.run("cargo", "build", "--offline", "--locked", "--manifest-path", "delivery/packer/Cargo.toml",
                     "--features", "preview", "--bin", "studio-fx-preview")
        self.compile("initial")

    def compile(self, label):
        binary = REPO / "target/debug/tickstage-compile"
        dest = self.work / label
        self.run(binary, "compile", self.source, "--targets", "studio-combat", "--out", dest,
                 output=self.work / f"{label}.compile.json")
        self.dist = dest / self.case["project"] / "studio-combat"
        verified = self.run(binary, "verify", self.dist, output=self.work / f"{label}.verify.json")
        require(json.loads(verified)["ok"] is True, "交付目录校验失败")
        self.info = inspect_bundle(self.dist, self.case)
        self.encounter = self.dist / "plugins/StudioCombat/projects" / self.case["project"] / "encounters/accept_live.encounter.json"
        save(self.work / f"{label}.bundle.json", self.info)
        self.evidence(label, self.work / f"{label}.bundle.json")

    def down(self):
        if self.started:
            self.run(BENCH, "down")
            self.started = False
            require(not (HOME / "state.env").exists(), "测试台尚有运行记录")

    def up(self, *args):
        text = self.run(BENCH, "up", *args)
        self.started = True
        for key, var in (("port", "PORT"), ("ws_port", "WS_PORT")):
            port = self.env["TICKSTAGE_BENCH_" + var]
            require(re.search(rf"\b{key}: {re.escape(port)}\b", text), f"{key} 非指定端口")

    def pid(self):
        text = self.run(BENCH, "status")
        match = re.search(r"server_pid: ([1-9]\d*)\s+client: .* pid: [1-9]\d*", text)
        require(match, "服务器或客户端进程缺失")
        return int(match[1])

    def start(self):
        require(not (HOME / "state.env").exists(), "已有测试台记录，请先核实归属")
        require(self.game.resolve().is_relative_to(REPO) and not self.game.is_symlink(),
                "客户端必须属于本 checkout 的独立 MCT_HOME")
        # Install the exact ZIP as a client resource pack. No extra HTTP listener,
        # server plugin or client mod. Only change this bench instance when idle.
        options = self.game / "options.txt"
        warmup = not options.is_file()
        if warmup:
            self.up()
            self.down()
        pack = self.game / "resourcepacks/accept-live.zip"
        require(not options.is_symlink()
                and not pack.is_symlink() and pack.parent.resolve().is_relative_to(self.game.resolve()),
                "客户端必须属于本 checkout 的独立 MCT_HOME")
        shutil.copyfile(self.dist / "resourcepack.zip", pack)
        self.pack_hash = sha(pack, "sha1")
        config = read(options)
        for key, value in {"resourcePacks": '["file/accept-live.zip"]', "guiScale": "2",
                           "fov": "0.0", "fovEffectScale": "0.0", "bobView": "false",
                           "gamma": "0.5", "renderClouds": '"false"'}.items():
            config, n = re.subn(rf"(?m)^{key}:.*$", f"{key}:{value}", config)
            require(n == 1, f"客户端设置缺失 {key}")
        options.write_text(config)
        self.up(*(["--no-build"] if warmup else []))
        self.initial_pid = self.pid()
        client_log = read(self.game / "logs/latest.log")
        packs = re.findall(r"Reloading ResourceManager: (.*)", client_log)
        require(packs and packs[-1] == "vanilla, file/accept-live.zip"
                and self.pack_hash == self.info["pack"]["sha1"], "客户端没有载入已校验的工程资源包")
        jars = sorted(read(HOME / "plugins.txt").splitlines())
        require(jars == ["./studio-combat-paper-0.1.0.jar", "./studio-fx-player-0.1.0.jar"], "插件清单不符")
        shutil.copyfile(HOME / "plugins.txt", self.work / "plugins.txt")
        listing = "\n".join(self.server("plugins", "plugins"))
        require("Server Plugins (2)" in listing and "StudioCombat, StudioFxPlayer" in listing, "运行中插件不符")
        self.evidence("plugins", self.work / "plugins.json")
        self.evidence("pluginFiles", self.work / "plugins.txt")

    def deploy(self, initial):
        require(self.pack_hash == self.info["pack"]["sha1"], "仅修改伤害却导致资源包发生变化")
        shutil.copytree(self.dist / "plugins", PLUGINS, dirs_exist_ok=True)
        if initial:
            path = PLUGINS / "StudioFxPlayer/config.yml"
            path.write_text(read(path).replace('sha1: ""', f'sha1: "{self.pack_hash}"'))
            reply = "\n".join(self.server("studiofx reload", "reload-fx"))
            require("，0 个文件未通过校验" in reply and self.info["binding"]["effectId"] in reply, "播放器重载失败")
        reply = "\n".join(self.server("scb reload", "reload" if initial else "reload-changed"))
        require("已回收进行中的局并重载" in reply and self.scenario + " " in "\n".join(self.server("scb scenarios")),
                "项目未被插件载入")
        require(self.pid() == self.initial_pid, "服务器 PID 发生变化")

    def session(self, name):
        self.out = self.work / name
        self.out.mkdir()
        self.sid = name

    def status(self, name=None):
        state = fields(self.server("scb status " + self.sid, name))
        require(state["session"] == self.sid and state["scenario"] == self.scenario and state["seed"] == "7",
                "会话、工程或种子不符")
        return state

    def close(self):
        # Let the real linger task do its work. A forced stop here would hide
        # a broken automatic cleanup path.
        deadline = time.monotonic() + 35
        while True:
            state = self.status()
            require(state["result"] == "finished", "回收时对局未正常结算")
            if state["state"] == "closed":
                require(state["closeReason"] == "linger_end", "会话未按自然结算路径回收")
                break
            require(time.monotonic() < deadline, "结算后未自动回收")
        residue(fields(self.server("scb residue", "residue")), self.sid)
        selector = '@e[nbt={Tags:["studio_combat:' + self.sid + '"]}]'
        empty = f"empty-{self.sid}"
        require(any(line.endswith(" " + empty) for line in self.server(
            f"execute unless entity {selector} unless entity @e[tag=studiofx.display] run say {empty}", "empty")),
            "世界仍有本局或播放器实体")
        self.evidence(self.sid + "/residue", self.out / "residue.json")

    def export(self, state, live=False, baseline=False):
        folder = PLUGINS / "StudioCombat/exports"
        prefix = self.sid + "." + state["encounter"] + ".s7."
        files = {k: folder / f"{prefix}{k}.json" for k in ("encounter", "inputs", "replay", "outcome")}
        require(not any(p.exists() for p in files.values()), "导出目录中已存在同名记录")
        require("已排队导出 " + self.sid in "\n".join(self.server("scb export " + self.sid, "export")), "导出没有排队")
        until = time.monotonic() + 45
        while True:
            jobs = fields(self.server("scb jobs"))
            require(jobs["failed"] == "0", "后台作业失败")
            if jobs["pending"] == "0" and jobs["running"] == "[]" and all(p.is_file() for p in files.values()):
                break
            require(time.monotonic() < until, "等待导出和后台作业完成超时")
        for key, file in files.items():
            files[key] = self.out / f"paper.{key}.json"
            shutil.copyfile(file, files[key])
        meta, inputs, replay = (load(files[k]) for k in ("outcome", "inputs", "replay"))
        src = REPO / "examples/combat/prism-choir.encounter.json" if baseline else self.encounter
        require(src.read_bytes() == files["encounter"].read_bytes() and sha(src) == meta["scenario"]["sha256"],
                "导出的遭遇战与输入工程编译结果不一致")
        require(meta["session"] == self.sid and meta["scenario"]["name"] == state["scenario"]
                and state["digest"] == meta["digest"] == replay["summary"]["digest"]
                and meta["seed"] == replay["seed"] == 7 and int(state["tick"]) == meta["ticksProcessed"]
                == replay["durationTicks"], "状态、回放与导出结果不一致")
        check_outcomes(json.loads(state["outcome"]), meta["outcome"], replay["summary"])
        validate_inputs(meta, inputs, live)
        if live:
            require(int(state["recordedInputs"]) == len(inputs) and
                    int(state["poseSubmits"]) == meta["rerun"]["inputs"]["poses"] and
                    int(state["externalInputs"]) == meta["externalInputs"], "服务器输入计数和导出文件不符")
        extra = ["--inputs", files["inputs"]] if live else []
        offline = self.out / "offline.replay.json"
        self.run("java", "-jar", CORE, "simulate", src, "--seed", "7", *extra, "--out", offline,
                 output=self.out / "simulate.json")
        require(sha(files["inputs"]) == sha(folder / (prefix + "inputs.json")), "重演输入发生变化")
        diff = compare(replay, load(offline))
        if diff["firstDifference"] is None and offline.read_bytes() != files["replay"].read_bytes():
            diff["firstDifference"] = {"tick": None, "field": "metadata or serialization"}
        diff.update({"encounterSha256": sha(src), "inputSha256": sha(files["inputs"]),
                     "inputCounts": meta["rerun"]["inputs"], "byteEqual": offline.read_bytes() == files["replay"].read_bytes()})
        save(self.out / "comparison.json", diff)
        for key in ("comparison", "paper.inputs", "paper.replay", "offline.replay"):
            self.evidence(f"{self.sid}/{key}", self.out / f"{key}.json")
        self.result["steps"][-1]["note"] = (
            f"{self.sid} · {state['tick']} tick · {state['digest']} · {len(inputs)} 条输入 · "
            f"{len(diff['phase']['paper'])} 次转阶段 · {len(diff['cast']['paper'])} 次施法")
        require(diff["firstDifference"] is None and diff["byteEqual"] and meta["rerun"]["check"]["match"] is True,
                "重演分歧，见 " + self.sid + "/comparison.json")
        require(diff["winner"][0] == "party" and diff["reason"][0] == "victory", "未以小队获胜结束")
        return replay, inputs

    def baseline(self):
        self.session("bench")
        shots = self.run(BENCH, "scenario", "prism-choir", "7", "--expect-digest", GOLD, "--expect-tick", "1599")
        for file in shots.splitlines():
            if file.endswith(".png"):
                shutil.copyfile(file, self.out / Path(file).name)
        shutil.copyfile(HOME / "status.json", self.out / "status.json")
        state = fields(load(self.out / "status.json")["data"]["output"])
        require(state["scenario"] == "prism-choir" and state["digest"] == GOLD and state["tick"] == "1599",
                "内置基线回归失败")
        self.export(state, baseline=True)
        self.out = self.work

    def auto(self):
        self.session("auto")
        self.server(f"scb start auto world 0.5 -60 0.5 {self.scenario} 7", "start")
        until = time.monotonic() + 70
        while True:
            state = self.status()
            require(state["mode"] == "sandbox" and state["pureAuto"] == "true", "自动局被玩家接管")
            if state["result"] == "finished":
                break
            require(state["result"] == "running" and time.monotonic() < until, "自动对照局未自然结束")
        self.close()
        self.export(state)
        self.out = self.work

    def fight(self, sid, damage, visual=False):
        self.session(sid)
        player = self.player
        self.server("time set noon")
        self.server("weather clear")
        self.server("gamerule minecraft:advance_time false")
        self.server("gamerule minecraft:natural_health_regeneration false")
        self.server(f"tp {player} 0.5 -60 -2.0 0 -10")
        self.server("gamemode survival " + player)
        self.server("effect clear " + player)
        self.server("clear " + player)
        self.server(f"effect give {player} minecraft:instant_health 1 3 true")
        require(any("game-mode-survival" in line for line in self.server(
            f"execute if entity @a[name={player},gamemode=survival] run say game-mode-survival")), "未切换生存模式")
        full = self.mct("status", "health", name="full")
        before = inventory(self.mct("inventory", "get", name="before"))
        if visual:
            reference = self.out / "expected.replay.json"
            self.run("java", "-jar", CORE, "simulate", self.encounter, "--seed", "7", "--out", reference,
                     output=self.out / "expected.json")
            trigger, = [e["tick"] for e in load(reference)["events"] if e.get("actor") == "boss"
                        and e.get("ability") == self.case["skill"] and e.get("fx") == self.info["key"]
                        and e["type"] == self.case["stage"]]
        self.server("tick rate 5" if visual else "tick rate 10")
        self.server(f"scb start {sid} world 0.5 -60 0.5 {self.scenario} 7 --live", "start")
        self.mct("chat", "command", f"scb join {sid} tester", "--via", "client", name="join")
        state = self.status("joined")
        require(state["mode"] == "live" and state["result"] == "running" and
                any(a["id"] == "tester" and a.get("player") == player and a["control"] == "scripted"
                    and a["hp"] == 20 for a in json.loads(state["actors"])), "未在满血时由客户端接管 live 玩家槽")
        entity = self.mct("entity", "list", "--radius", "4", name="entities")["entities"]
        proxies = [e for e in entity if e["type"] == "minecraft:interaction" and e["alive"]]
        require(len(proxies) == 1 and proxies[0]["distance"] <= 3, "没有唯一的近战目标")
        selector = '@e[type=minecraft:item_display,nbt={Tags:["studio_combat:' + sid + '"]}]'
        models = self.server(f"execute as {selector} run data get entity @s item", "actor-models")
        parts = re.findall(r'"minecraft:item_model": "([^"]+)"', "\n".join(models))
        require(self.info["parts"] and sorted(parts) == sorted(self.info["parts"]), "Boss 实体不是工程角色包完整骨架")
        self.shot("boss")
        if visual:
            from live_visual import capture
            sample = capture(self, trigger)
        hurt = self.mct("status", "health", name="hurt")
        until = time.monotonic() + 20
        while hurt["health"] == 20 and time.monotonic() < until:
            hurt = self.mct("status", "health", name="hurt")
        health(full, hurt, damage)
        self.server("tick rate 20")
        self.mct("look", "entity", "--id", str(proxies[0]["id"]))
        for i in range(4):
            hit = self.mct("entity", "attack", "--id", str(proxies[0]["id"]), "--max-distance", "3", name=f"attack-{i}")
            require(hit["success"] and hit["entityId"] == proxies[0]["id"]
                    and hit["entityType"] == "minecraft:interaction", "客户端没有击中 Boss")
            # The server resets the vanilla cooldown on each accepted attack.
            if i != 3:
                time.sleep(0.35)
        state = self.status("finished")
        require(state["result"] == "finished" and state["mode"] == "live" and state["skippedHealthEvents"] == "0",
                "未自然结算或跳过了生命值事件")
        after = inventory(self.mct("inventory", "get", name="after"))
        rewards(self.case["drop"], before, after)
        self.shot("victory")
        self.close()
        replay, inputs = self.export(state, live=True)
        event_tick = live_events(replay, inputs, self.case, self.info, damage)
        outcome = {"scenario": self.scenario, "pid": self.pid(), "skill": self.case["skill"],
                   "triggerTick": event_tick, "expectedDamage": damage, "before": full["health"],
                   "after": hurt["health"], "items": dict(after), "digest": state["digest"]}
        require(outcome["pid"] == self.initial_pid, "对局期间服务器重启")
        save(self.out / "fight.json", outcome)
        for key in ("full", "hurt", "before", "after", "fight", "actor-models"):
            self.evidence(f"{sid}/{key}", self.out / f"{key}.json")
        if visual:
            from live_visual import check_visual
            check_visual(self, sample, replay, event_tick)
        self.out = self.work
        return outcome

    def run_all(self):
        with self.step("生成独立验收工程，编译并校验插件交付物"):
            self.build()
        try:
            with self.step("启动隔离 Paper 和 mct，核验两个插件与客户端资源包"):
                self.start()
            if self.id == "A4":
                with self.step("内置 prism-choir 基线与核心复演"):
                    self.baseline()
            with self.step("加载本工程的角色包、技能和遭遇战"):
                self.deploy(True)
            if self.id == "A4":
                with self.step("统一工程自动对照局与核心复演"):
                    self.auto()
                with self.step("真实玩家参战，导出实际位姿和近战输入，逐帧重演"):
                    self.fight("player", 4)
            else:
                with self.step("实机掉血、攻击、奖励、回收，核对 bbmodel 动画和同机位截图"):
                    first = self.fight("live", 4, visual=True)
                with self.step("修改技能伤害、重新编译、同进程热重载，再次实战"):
                    change_damage(self.source, self.case)
                    self.compile("changed")
                    self.deploy(False)
                    second = self.fight("reloadtest", 7)
                    require(first["pid"] == second["pid"] and first["after"] != second["after"], "重载未生效")
                    save(self.work / "reload-check.json", [first, second])
                    self.evidence("reload", self.work / "reload-check.json")
        except Exception as exc:
            if self.started and not isinstance(exc, InterruptedError):
                for action in [lambda: self.mct("events", "tail", "10", name="failure-events"),
                               lambda: self.shot("failure")]:
                    try:
                        action()
                    except Exception:
                        traceback.print_exc()
            raise
        finally:
            if self.started:
                with self.step("停止客户端与服务器，检查运行记录和日志"):
                    self.down()
                    for role, folder in (("paper", SERVER), ("client", self.game)):
                        log = self.work / (role + ".log")
                        shutil.copyfile(folder / "logs/latest.log", log)
                        self.evidence(role, log)
                    require(not re.search(r"/ERROR\]|^\s*at [\w.$/]+\(.*?\.java:\d+\)|^Caused by:",
                                          read(self.work / "paper.log"), re.M), "Paper 日志中存在错误或异常栈")


def main():
    check = Check(sys.argv[1])

    def stop(*_):
        raise InterruptedError("实机验收中断")

    signal.signal(signal.SIGTERM, stop)
    try:
        check.run_all()
        reason = ("玩家掉血、击杀奖励、实体回收、技能动画与同进程热重载通过" if check.id == "A3" else
                  "内置、工程自动、真实玩家三局与核心逐字节一致")
        check.result.update(status="pass", reason=reason)
        return 0
    except BaseException as exc:
        traceback.print_exc()
        check.result["reason"] = str(exc).replace(str(REPO), ".")[:350]
        return 1
    finally:
        save(Path(os.environ["ACCEPT_RESULT"]), check.result)


if __name__ == "__main__":
    sys.exit(main())
