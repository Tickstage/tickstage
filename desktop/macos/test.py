"""python3 -B desktop/macos/test.py out/macos-.../Tickstage.app
在本机图形会话里用 LaunchServices 和 MyGo 自有 QA 通道验收，不向其他应用发送输入。
"""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time

import build


def isolated(out):
    home, tmp, tools = out / "home", out / "tmp", out / "tools"
    for directory in (home, tmp, tools):
        directory.mkdir()
    # 真实资源模块按账户记录寻找缓存，改 HOME 不足以隔离。此替身只接受版本检查与
    # 离线 resolve，真实 Python 导入测试单独进行，不调用任何真实缓存接口。
    python = tools / "python3"
    python.write_text(f"""#!{sys.executable} -I
import sys
from pathlib import Path
args = sys.argv[1:]
if args[:4] != ['-I', '-S', '-B', '-c']:
    raise SystemExit(1)
if len(args) == 5 and 'sys.version_info' in args[4]:
    Path(__file__).with_name("checked").touch()
    raise SystemExit(sys.version_info < (3, 9))
if args[5:] != ['resolve']:
    raise SystemExit(1)
Path(__file__).with_name('offline').touch()
print('{{"ok":true,"visualReady":false}}')
""")
    python.chmod(0o755)
    return dict(HOME=str(home), TMPDIR=str(tmp), PATH="/usr/bin:/bin:/usr/sbin:/sbin",
                TICKSTAGE_DATA_DIR=str(out / "个人数据 Tickstage"), TICKSTAGE_PYTHON_DIR=str(tools),
                TICKSTAGE_WINDOW="980x640", TICKSTAGE_CONFIG_DIR=str(out / "settings"),
                TICKSTAGE_ROOT="/nonexistent", STUDIO_DIRECTOR_BIN="/nonexistent",
                STUDIO_FX_BIN="/nonexistent", TICKSTAGE_VIEWD="/nonexistent")


class Window:
    def __init__(self, app, folder, env):
        folder.mkdir()
        self.cmd, self.log = folder / "cmds", folder / "log"
        self.cmd.touch()
        self.seq = 0
        args = ["/usr/bin/open", "-n", "-W", "--stdout", folder / "stdout",
                "--stderr", folder / "stderr"]
        for key, val in dict(env, TICKSTAGE_QA_CMDS=self.cmd, TICKSTAGE_QA_LOG=self.log).items():
            args.extend(["--env", f"{key}={val}"])
        self.proc = subprocess.Popen([*args, app], cwd=folder, env=env)

    def send(self, cmd, **kwargs):
        self.seq += 1
        with self.cmd.open("a") as f:
            print(json.dumps(dict(cmd=cmd, id=self.seq, **kwargs)), file=f)
        expected = "capture_done" if cmd == "capture" else cmd
        until = time.monotonic() + 25
        while time.monotonic() < until:
            if self.log.exists():
                for line in reversed(self.log.read_bytes().splitlines()):
                    try:
                        r = json.loads(line)
                    except ValueError:
                        continue
                    if r.get("id") == self.seq and r.get("cmd") == expected:
                        assert r["ok"], r
                        return r.get("state")
            if self.proc.poll() is not None:
                raise RuntimeError(f"窗口提前退出，详见 {self.log.parent}")
            time.sleep(.05)
        raise TimeoutError(f"{cmd}，详见 {self.log.parent}")

    def wait(self, test):
        until = time.monotonic() + 25
        while time.monotonic() < until:
            state = self.send("state")
            if test(state):
                return state
            assert not state.get("problem"), state["problem"]
        raise TimeoutError(state)

    def capture(self, name):
        path = self.log.parent / (name + ".png")
        self.send("capture", path=str(path))
        assert path.read_bytes().startswith(b"\x89PNG") and path.stat().st_size > 10000

    def close(self):
        if self.proc.poll() is None:
            with self.cmd.open("a") as f:
                print('{"cmd":"quit"}', file=f)
            assert self.proc.wait(timeout=20) == 0


def frame(s):
    return s["hasFrame"] and s["accepted"] == s["frameRev"] > 0 and not s["usesResources"]


def smoke(app, out, env):
    root = Path(env["TICKSTAGE_DATA_DIR"]) / "Workspace"
    scene = root / "fixtures/core/minimal.json"
    window = Window(app, out / "first", env)
    try:
        window.wait(lambda s: s["page"] == 0)
        # 首页仅展示前六张卡，另外两个示例用文件打开。
        window.wait(lambda _: window.log.read_bytes().count(b" ok=true ") >= 6)
        window.capture("01-home")
        for i, name in enumerate(("examples/effects/astral-lotus.ts", "examples/projects/lantern-orbit",
                                  "examples/layers/star-rite.json", "examples/layers/prism-ward.json",
                                  "examples/effects/frost-bloom.ts", "examples/effects/copper-bell.ts",
                                  "fixtures/core/showcase.json", "fixtures/core/minimal.json"), 2):
            path = root / name
            window.send("open", path=str(path), tick=18)
            state = window.wait(lambda s: frame(s) and s["doc"]["path"] == str(path))
            print(name, "frame", state["frameRev"], flush=True)
            window.capture(f"{i:02}-{path.stem}")
        change = json.loads(scene.read_bytes())
        change["environment"]["sky"] = [0.09, 0.12, 0.26]
        # 最小例仅有粒子。加入 showcase 的自有展示体，预检不需要任何外部素材。
        change["displays"] = json.loads((root / "fixtures/core/showcase.json").read_bytes())["displays"]
        change["durationTicks"] = 160
        change["emitters"] = []
        change["blocks"] = []
        temp = scene.with_suffix(".new")
        temp.write_text(json.dumps(change))
        temp.replace(scene)
        after = window.wait(lambda s: frame(s) and s["extCount"] > 0 and s["baseSha"] != state["baseSha"])
        window.capture("10-reload")
        window.send("edit", ptr="/seed", value=77, label="seed")
        window.wait(lambda s: frame(s) and s["accepted"] > after["accepted"] and s["edits"])
        window.send("save")
        window.wait(lambda s: frame(s) and not s["edits"])
        saved = scene.read_bytes()
        assert json.loads(saved)["seed"] == 77
        window.send("precheck")
        delivery = window.wait(lambda s: "deliver" in s)["deliver"]
        assert not delivery["preErr"] and delivery["ok"], delivery
        print("studio-fx", delivery["status"], flush=True)
        window.send("open", path=str(root / "examples/combat/bramble-gate.replay.json"))
        window.wait(lambda s: s.get("combat", {}).get("instances", 0) > 0)
        window.send("combat_seek", t=40)
        combat = window.wait(lambda s: s["combat"]["imgTick"] == 40 and s["combat"]["shot"])["combat"]
        assert not combat["renderErr"], combat
        print("studio-director", combat["instances"], combat["shot"], combat["imgTick"], flush=True)
        window.capture("11-combat")
        window.send("combat_play")
        # 窗口被遮挡时 macOS 可能暂停绘制。连续保留 MyGo 实际绘制的画面和对应播放头。
        # 以经过的时间为限，避免快速渲染时，八次抓帧耗时不足半秒。
        until = time.monotonic() + 6
        for i in range(60):
            window.capture(f"12-playing-{i}")
            playing = window.send("state")
            if playing["combat"]["imgTick"] >= 50 or time.monotonic() >= until:
                break
            time.sleep(.1)
        assert playing["combat"]["playing"] and playing["combat"]["imgTick"] >= 50, playing["combat"]
        print("播放已前进到", playing["combat"]["imgTick"], flush=True)
        window.send("combat_pause")
        window.wait(lambda s: not s["combat"]["playing"])
        window.capture("13-paused")
    finally:
        window.close()
    assert (out / "tools/checked").is_file()
    assert not (out / "tools/offline").exists()  # 精选样例无需解析游戏资源。
    assert (out / "settings/settings.json").is_file()
    assert not (root / "sdk").resolve().is_relative_to(app)
    # 模拟上个版本的运行时，测试新版本切换，同时保留个人作品。
    current = (root / "sdk").resolve()
    old = current.parents[1] / "previous"
    old.mkdir()
    (old / "sdk").mkdir()
    link = root / "previous-sdk"
    link.symlink_to(old / "sdk")
    link.replace(root / "sdk")
    window = Window(app, out / "restart", env)
    try:
        window.wait(lambda s: s["page"] == 0)
        assert scene.read_bytes() == saved and (root / "sdk").resolve() == current
        window.send("open", path=str(scene))
        window.wait(frame)
    finally:
        window.close()


def main():
    if not __debug__ or len(sys.argv) != 2:
        sys.exit(__doc__)
    source = Path(sys.argv[1]).resolve(strict=True)
    runtime, samples = build.resources()
    build.audit(source, runtime, samples)
    out = build.fresh("macos-qa-")
    print("QA", out, flush=True)
    app = out / "搬迁 到这里" / "Tickstage.app"
    shutil.copytree(source, app)
    env = isolated(out)
    launcher = app / "Contents/MacOS/Tickstage"
    check = [launcher, "--check-runtime"]
    subprocess.run(check, env={k:v for k,v in env.items() if k != "TICKSTAGE_PYTHON_DIR"}, cwd=out, check=True)
    for key, message in (("TICKSTAGE_NODE", "Node.js 24"), ("TICKSTAGE_PYTHON_DIR", "Python 3.9")):
        p = subprocess.run(check, env={**env, key: str(out / "missing")}, cwd=out, capture_output=True, text=True)
        assert p.returncode == 1 and message in p.stderr, p
        print(p.stderr.strip(), flush=True)
    subprocess.run([sys.executable, "-I", "-S", "-B", "-c",
                    "import os,sys;sys.path.insert(0,os.getcwd());from local.resources.__main__ import main"],
                   cwd=app / "Contents/Resources/Runtime", env=env, check=True)
    smoke(app, out, env)
    build.audit(app, runtime, samples)
    print("通过", out)


if __name__ == "__main__":
    main()
