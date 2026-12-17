"""Real macOS window QA. Run with the stage backends and TICKSTAGE_VIEWD configured:
python3 -B desktop/qa/stage.py PATH_TO_DESKTOP_BINARY NEW_OUTPUT_DIR
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "desktop/macos"))
from test import Window


class StageWindow(Window):
    def __init__(self, exe, folder, workspace):
        self.cmd, self.log = folder / "cmds", folder / "log"
        self.cmd.touch()
        self.seq = 0
        env = dict(os.environ, TICKSTAGE_ROOT=str(ROOT), TICKSTAGE_WINDOW="1080x680",
                   TICKSTAGE_CONFIG_DIR=str(folder / "settings"), TICKSTAGE_QA_CMDS=str(self.cmd),
                   TICKSTAGE_QA_LOG=str(self.log), TMPDIR=str(folder))
        self.proc = subprocess.Popen([exe, workspace, "--fx", "noon", "--tick", "24"],
                                     cwd=ROOT, env=env, stderr=(folder / "stderr").open("w"))

    def redraw(self):
        # With a sleeping display macOS can stop delivering frame callbacks.
        # Resize only this window to force the actual MyGo view to lay out.
        self.width = 1090 if getattr(self, "width", 1080) == 1080 else 1080
        self.send("resize", w=self.width, h=680)
        self.send("capture", path=str(self.log.parent / "layout.png"))

    def capture(self, name):
        self.redraw()
        super().capture(name)

    def ready(self, revision, subject, tick=None):
        state = self.wait(lambda s: s.get("stage", {}).get("revision") == revision
                          and s["stage"]["subject"]["id"] == subject
                          and not s["stage"]["loading"]
                          and (tick is None or s["frameTick"] == tick))
        assert not state["stage"]["problem"], state
        self.redraw()
        state = self.wait(lambda s: min(s["viewport"]) > 300 and s["stage"]["rendered"])
        assert min(state["viewport"]) > 300, state
        return state


def fingerprint(root):
    return {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in root.rglob("*") if p.is_file()}


def check(exe, out):
    out.mkdir()
    workspace = out / "mist"
    entry = workspace / "src/main.ts"
    versions = workspace / "out/revisions"
    latest = versions / "latest"

    def stage(*args, ok=True):
        proc = subprocess.run([ROOT / "stage", *args], cwd=ROOT, stdout=subprocess.PIPE)
        result = json.loads(proc.stdout)
        assert result["ok"] == ok and (proc.returncode == 0) == ok, result
        return result

    stage("init", workspace)
    shutil.copytree(ROOT / "examples/author/mist", entry.parent, dirs_exist_ok=True)
    timing = entry.with_name("timing.ts")
    source = timing.read_text()
    timing.write_text(source.replace("marks = 24", "marks = 12"))
    first = stage("make", entry, "--check")["revision"]
    old = fingerprint(versions / first)
    w = StageWindow(exe, out, workspace)
    try:
        w.ready(first, "noon", 24)
        w.send("orbit", dx=37, dy=-23)
        w.send("select", key="l:noon")
        before = w.wait(lambda s: s["camTouched"] and s["sel"] == "l:noon")
        w.capture("01-noon")
        timing.write_text(source)
        failed = stage("make", entry, "--fx", "missing", ok=False)
        assert latest.read_text().strip() == first
        w.wait(lambda s: s["stage"].get("lastRun", {}).get("OK") is False)
        w.ready(first, "noon", 24)
        w.capture("02-failed")
        second = stage("make", entry, "--check")["revision"]
        assert second == failed["revision"] != first
        after = w.ready(second, "noon", 24)
        for field in ("sel", "orbit", "camMode", "camTouched", "tick"):
            assert before[field] == after[field], field
        assert after["stage"]["previous"] == first
        w.send("stage_compare")
        w.send("tick", t=25)
        w.redraw()
        w.wait(lambda s: s["stage"].get("previousTick") == s["frameTick"] == 25
               and s["stage"]["previousCamera"] == s["frameCam"] and s["stage"]["sameSize"]
               and s["stage"]["rendered"] and s["viewport"][0] < 600)
        assert "models/noon.bbmodel" in w.send("state")["stage"]["changes"]
        w.capture("03-compare")
        w.send("stage_compare")
        w.send("stage_select", kind="model", subject="keeper", take="cast")
        w.ready(second, "keeper")
        w.send("tick", t=12)
        w.ready(second, "keeper", 12)
        w.capture("04-model")
        w.send("stage_select", kind="fx", subject="toll")
        w.ready(second, "toll", 2)
        w.capture("05-vanilla")
        w.send("stage_select", kind="encounter", subject="harbour", take="dial")
        assert not w.ready(second, "harbour")["stage"]["evidence"]
        w.send("tick", t=24)
        w.ready(second, "harbour", 24)
        w.capture("06-simulation")
        stage("inspect", workspace, "--encounter", "harbour", "--ticks", "24")
        w.wait(lambda s: s["stage"]["lastRun"]["Preview"]["Encounter"] == "harbour")
        w.send("open", path=str(workspace), encounter="harbour", shot="portrait", tick=24)
        assert w.ready(second, "harbour", 24)["stage"]["evidence"]
        w.capture("07-replay")
        timing.write_text(source.replace("marks = 24", "marks = 12"))
        assert stage("make", entry, "--check")["revision"] == first
        refresh = w.ready(first, "harbour", 24)
        assert refresh["stage"]["subject"]["take"] == "portrait"
        assert refresh["stage"]["previous"] == second
        w.send("stage_compare")
        w.send("tick", t=28)
        w.wait(lambda s: s["stage"].get("previousTick") == s["frameTick"] == 28)
        w.capture("07b-encounter-compare")
        timing.write_text(source)
        assert stage("make", entry, "--check")["revision"] == second
        assert w.ready(second, "harbour", 28)["stage"]["compare"]
        w.send("open", path=str(versions / first / "project"), fx="noon", tick=24)
        assert w.ready(first, "noon", 24)["stage"]["pin"] == first
        w.capture("08-pinned")
        w.send("stage_pin", revision="")
        w.ready(second, "noon", 24)
        sentinel = out / "unexpected"
        entry.write_text("import fs from 'node:fs'; fs.writeFileSync(" + json.dumps(str(sentinel)) + ", 'ran')")
        latest.write_text("../bad\n")
        bad = w.wait(lambda s: "latest" in s["stage"]["problem"])
        assert bad["stage"]["revision"] == second
        w.capture("09-invalid")
        latest.write_text(second + "\n")
        w.wait(lambda s: s["stage"]["latest"] == second and not s["stage"]["loading"])
        w.ready(second, "noon", 24)
        assert not sentinel.exists()
        assert old == fingerprint(versions / first)
        frozen = fingerprint(workspace)
        w.send("open", path=str(entry), fx="noon", tick=24)
        w.ready(second, "noon", 24)
        w.send("stage_compare")
        w.wait(lambda s: s["stage"]["compare"] and s["stage"]["previous"] == first)
        assert frozen == fingerprint(workspace) and not sentinel.exists()
        motion = out / "motion"
        stage("init", motion)
        shutil.copytree(ROOT / "examples/author/motion", motion / "src", dirs_exist_ok=True)
        flight = stage("make", motion / "src/main.ts", "--check")["revision"]
        snapshot = fingerprint(motion)
        w.send("open", path=str(motion), fx="flight", tick=16)
        assert w.ready(flight, "flight", 16)["sel"] == "l:ray"
        w.capture("10-scene")
        assert snapshot == fingerprint(motion)
        print("Stage desktop OK", first, second, flight, out)
    finally:
        w.close()


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
