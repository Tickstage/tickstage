"""Run real-window replay QA on macOS without screen recording or global input.

python3 -B desktop/qa/combat_metal.py NEW_DIR STUDIO_DIRECTOR [seconds] [--readback]
Go's build overlay adds timing probes to a disposable test build only. Match
the RGBA checksum in the scene to the director frame, including deferred Metal
draws. Count a changed image only when its drawable has a nonzero presentedTime.
With --readback, count changed pixels in the window's software capture instead.
"""
from pathlib import Path
import argparse
import json
import os
import shutil
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "desktop/app"
PROBE = r"""
var combatSamples sync.Map
var combatPresented = objc.NewBlock(func(_ objc.Block, d objc.ID) {
    id := objc.Send[uint64](d, sel("drawableID"))
    if sum, ok := combatSamples.LoadAndDelete(id); ok {
        fmt.Printf("screen %08x %.9f\n", sum, objc.Send[float64](d, sel("presentedTime")))
    }
})

func combatPixels(s *scene.Scene) uint32 {
    for i := range s.Ops {
        im := s.Ops[i].Image
        if im != nil && im.W == 960 && im.H == 540 && len(im.Pix) == 960*540*4 {
            return crc32.ChecksumIEEE(im.Pix)
        }
    }
    return 0
}

func combatObserve(drawable id, sum uint32) {
    d := objc.ID(drawable)
    combatSamples.Store(objc.Send[uint64](d, sel("drawableID")), sum)
    d.Send(sel("addPresentedHandler:"), combatPresented)
}
"""


# When the display is locked, the OS suspends window animations. An explicit
# capture of this window will still build and rasterize its entire scene.
# Use the raw CapturePage buffer before PNG compression. This measures UI
# readback throughput, never display presentation or hardware refresh rate.
READBACK = r"""
func sampleCombatWindow(a *App) {
    start := time.Now()
    ticker := time.NewTicker(time.Second/60)
    defer ticker.Stop()
    for range ticker.C {
        done := make(chan struct{})
        a.win.Update(func(){
            defer close(done)
            if a.closed || !a.cb.playing { return }
            w,h,b := a.win.CombatReadback()
            if w == 0 || h == 0 || a.cb.bmp == nil { return }
            // Center of the battle image. Exclude the toolbar, timer and timeline.
            var sum uint32
            for y := h*24/100; y < h*43/100; y++ {
                sum = crc32.Update(sum, crc32.IEEETable, b[4*(y*w+w*3/8):4*(y*w+w*5/8)])
            }
            fmt.Printf("readback %08x %.9f %.0f %.3f %d %d\n", sum, time.Since(start).Seconds(),
                a.cb.imgTick, a.cb.renderMs, w, h)
        })
        <-done
    }
}
"""


def build(out, env, readback):
    module = subprocess.check_output(
        ["go", "list", "-m", "-f", "{{.Dir}}", "github.com/egoist/mygo"],
        cwd=APP, env=env, text=True).strip()
    # Go forbids overlays of the module cache. Resolve a private copy with a
    # separate modfile so neither the project nor the shared cache is edited.
    local = out / "mygo"
    shutil.copytree(module, local)
    modfile = out / "qa.mod"
    modfile.write_text((APP / "go.mod").read_text() + '\nreplace github.com/egoist/mygo => '
                       + json.dumps(str(local)) + '\n')
    shutil.copyfile(APP / "go.sum", out / "qa.sum")
    metal = local / "internal/gpu/metal"
    overlay = {}

    def instrument(path, replacements, extra=""):
        text = path.read_text()
        for before, after in replacements:
            if text.count(before) != 1:
                raise RuntimeError(f"Incompatible source in {path}: {before}")
            text = text.replace(before, after)
        target = out / path.name
        target.write_text(text + extra)
        overlay[str(path)] = str(target)

    instrument(metal / "metal.go", [
        ('"fmt"', '"fmt"\n\t"hash/crc32"'),
        ('if sync {\n\t\tsend(cb, "commit")',
         'combatObserve(drawable, combatPixels(s))\n\tif sync {\n\t\tsend(cb, "commit")')
    ], PROBE)
    instrument(metal / "present.go", [
        ("type pendingFrame struct {", "type pendingFrame struct {\n\tsum uint32"),
        ("r.pending = pendingFrame{cb:", "r.pending = pendingFrame{sum: combatPixels(s), cb:"),
        ('send(p.cb, "presentDrawable:", drawable)',
         'combatObserve(drawable, p.sum)\n\tsend(p.cb, "presentDrawable:", drawable)'),
    ])
    instrument(APP / "ws_combat.go", [
        ('"fmt"', '"fmt"\n\t"hash/crc32"'),
        ('a.cb.imgTick, a.cb.imgShot = t, a.cb.shot',
         'a.cb.imgTick, a.cb.imgShot = t, a.cb.shot\n'
         '\tfmt.Printf("image %08x %s %s %.0f %.3f\\n", crc32.ChecksumIEEE(img.Pix), '
         'a.cb.rp.ID, shotName(a.cb.shot), t, a.cb.renderMs)'),
    ])
    if readback:
        instrument(local / "content.go", [], """
func (w *Window) CombatReadback() (int, int, []byte) { return w.conn.Capture() }
""")
        instrument(APP / "main.go", [
            ('"fmt"', '"fmt"\n\t"hash/crc32"'),
            ("a.qa = startQA(a)", "a.qa = startQA(a)\n\t\tgo sampleCombatWindow(a)"),
        ], READBACK)
    config = out / "overlay.json"
    config.write_text(json.dumps({"Replace": overlay}))
    subprocess.run(["go", "build", "-modfile", modfile, "-overlay", config, "-o", out / "desktop", "."],
                   cwd=APP, env=env, check=True)


def replay(out, env, name, seconds, readback):
    log, cmds = out / f"{name}.jsonl", out / f"{name}.cmds"
    trace = out / f"{name}.trace"
    cmds.touch()
    env = dict(env, TICKSTAGE_QA_LOG=str(log), TICKSTAGE_QA_CMDS=str(cmds))
    path = ROOT / "examples/combat" / f"{name}.replay.json"
    with trace.open("w") as fp:
        proc = subprocess.Popen([out / "desktop", path], env=env, stdout=fp, stderr=fp)
        serial = 0

        def command(cmd, **args):
            nonlocal serial
            serial += 1
            with cmds.open("a") as stream:
                print(json.dumps(dict(cmd=cmd, id=serial, **args)), file=stream)
            deadline = time.monotonic() + 6
            while time.monotonic() < deadline:
                if log.exists():
                    for line in log.read_text().split("\n")[:-1]:
                        result = json.loads(line)
                        if result.get("id") == serial:
                            assert result["ok"], result
                            return result
                if proc.poll() is not None:
                    raise RuntimeError(f"Window exited, see {trace}")
                time.sleep(.015)
            raise TimeoutError(cmd)

        try:
            for _ in range(60):
                cb = command("state")["state"].get("combat", {})
                if cb.get("shot") == "auto_full" and cb.get("instances"):
                    break
            assert cb["replay"] == name and not cb["playing"] and not cb["renderErr"], cb
            command("combat_play")
            time.sleep(seconds)
            command("combat_pause")
            for _ in range(30):
                cb = command("state")["state"]["combat"]
                if abs(cb["tick"] - cb["imgTick"]) <= .5:
                    break
            assert abs(cb["tick"] - cb["imgTick"]) <= .5 and not cb["renderErr"], cb
            command("capture", path=str(out / f"{name}.png"))
            command("quit")
            assert proc.wait(timeout=6) == 0
            assert (out / f"{name}.png").stat().st_size > 0
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=6)

    images, screens, samples = {}, [], []
    for line in trace.read_text().splitlines():
        if line.startswith("image "):
            _, crc, source, shot, tick, ms = line.split()
            assert source == name and shot == "auto_full"
            images[crc] = (int(tick), float(ms))
        if line.startswith("readback "):
            _, crc, at, tick, ms, width, height = line.split()
            samples.append((float(at), crc, int(tick), float(ms)))
        if line.startswith("screen "):
            _, crc, at = line.split()
            if float(at) > 0 and crc != "00000000":
                screens.append((float(at), crc))
    if not readback:
        samples = [(at, crc, *images[crc]) for at, crc in sorted(screens)]
    visible = []
    for at, crc, tick, ms in samples:
        if not visible or (visible[-1][1] != crc and visible[-1][2] != tick):
            visible.append((at, crc, tick, ms))
    # Exclude the first second and the pause boundary. Keep missing ticks.
    warm = [v for v in visible if 20 <= v[2] < int(20 * seconds)]
    if len(warm) < 2:
        raise RuntimeError(f"No measurable interval. Check for an occluded or locked display. See {trace}")
    gaps = [1000 * (b[0] - a[0]) for a, b in zip(warm, warm[1:])]
    assert all(a[2] < b[2] for a, b in zip(warm, warm[1:]))
    ms = [v[3] for v in warm]
    return dict(replay=name, measurement="window_readback" if readback else "metal_presented",
                fps=(len(warm)-1)/(warm[-1][0]-warm[0][0]),
                first_tick=warm[0][2], last_tick=warm[-1][2], frames=len(warm),
                missed=warm[-1][2]-warm[0][2]+1-len(warm),
                interval_median_ms=statistics.median(gaps),
                interval_p95_ms=sorted(gaps)[int(len(gaps)*.95)],
                interval_max_ms=max(gaps), render_median_ms=statistics.median(ms),
                render_p95_ms=sorted(ms)[int(len(ms)*.95)])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("director", type=Path)
    parser.add_argument("seconds", nargs="?", default=12, type=float)
    parser.add_argument("--readback", action="store_true", help="measure offscreen window readback only")
    args = parser.parse_args()
    if not 2 <= args.seconds <= 39:
        parser.error("choose 2 to 39 seconds, within the shorter replay")
    out = args.out.resolve()
    out.mkdir(parents=True)
    env = dict(os.environ, GOPROXY="off", STUDIO_DIRECTOR_BIN=str(args.director.resolve()),
               TICKSTAGE_ROOT=str(ROOT), TICKSTAGE_CONFIG_DIR=str(out / "config"))
    build(out, env, args.readback)
    results = []
    for name in ("prism-choir", "bramble-gate"):
        result = replay(out, env, name, args.seconds, args.readback)
        print(json.dumps(result), flush=True)
        results.append(result)
    (out / "summary.json").write_text(json.dumps(results, indent=2))
