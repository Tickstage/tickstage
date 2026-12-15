"""Synthetic delivery and real MyGo window QA. Never imports a live cache.
python3 -B desktop/qa/resources.py fixtures NEW-DIR STUDIO-FX
python3 -B desktop/qa/resources.py window NEW-DIR STUDIO-FX VIEWD DESKTOP
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import time
import tempfile
import zipfile
import zlib

ROOT = Path(__file__).resolve().parents[2]


def write(path, obj):
    path.parent.mkdir(exist_ok=True, parents=True)
    path.write_text(json.dumps(obj, sort_keys=True, indent=2))


def png(color):
    def chunk(tag, body):
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))

    raw = b"".join(b"\0" + b"".join(bytes(color(x, y)) for x in range(16)) for y in range(16))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 16, 16, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


# Only placed in the test's isolated Python package. The real executable
# still runs python3 -I -S -B and the unmodified production CLI.
STUB = """
import socket
from pathlib import Path
def denied(*args, **kwargs):
    raise AssertionError('No network in resource QA')
socket.socket.connect = denied
socket.create_connection = denied
from local.resources import cache
from local.resources.test_cache import Server
here = Path(__file__).resolve().parents[2]
cache.user_root = lambda: here / "private"
def transport(url, limit):
    with (here / "calls").open("a") as f:
        f.write(url.split("/")[-1]+"\\n")
    if not (here / "mock.zip").exists():
        raise AssertionError("Offline transport")
    srv = Server()
    srv.client = srv.add((here / "mock.zip").read_bytes(), "client.jar")
    srv.publish()
    return srv(url, limit)
cache.request = transport
"""


def fixtures(out, fx):
    out.mkdir(mode=0o700, parents=True)
    pkg = out / "runtime/local"
    shutil.copytree(ROOT / "local/resources", pkg / "resources", ignore=shutil.ignore_patterns("__pycache__"))
    (pkg / "__init__.py").write_text(STUB)
    (out / "calls").touch()
    (out / "home").mkdir()
    with zipfile.ZipFile(out / "mock.zip", "w") as z:
        z.writestr("version.json", '{"id":"1.21.11","pack_version":{"resource_major":75}}')
        z.writestr("assets/minecraft/models/item/probe.json", '{"qa":"private-marker"}')
        z.writestr("assets/minecraft/particles/end_rod.json", '{"textures":["qa_sprite"]}')
        z.writestr("assets/minecraft/textures/particle/qa_sprite.png", png(lambda x,y: (255,30,15,255)))
        z.writestr("assets/minecraft/textures/item/probe.png", png(
            lambda x,y: (12,242,187,255) if (x+y)//3%2 else (23,113,235,255)))
    # Both effects reference an external texture. A third, authored draft
    # supplies its own texture for the same ID.
    draft = out / "project"
    model = {"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/probe"}}
    write(draft / "model.json", model)
    srcs = []
    for name in ("ribbon", "second"):
        src = draft / f"{name}.fx.json"
        write(src, {
            "format":"studio-fx-source", "formatVersion":1,"id":name,"version":"0.1.0",
            "namespace":"sample","durationTicks":60,"anchor":{"mode":"caster","followYaw":False},
            "models":[{"id":"shape","model":"model.json"}],
            "entities":[{"id":"tile","model":"shape","brightness":15,"spawnTick":0,"despawnTick":60,
                         "keyframes":[{"tick":0,"translation":[0,1,0],"rotation":[0,0,-12]},
                                      {"tick":58,"translation":[0,1.4,0],"rotation":[0,0,12]}]}],
            "particles":[{"pattern":"ring","start":14,"end":40,"every":4,"offset":[0,1.2,0],
                          "radius":0.88,"points":12,"particle":"minecraft:end_rod","speed":0}]
        })
        srcs.append(src)
    for args in (["build", *srcs,"--out",out/"bundle"],["verify",out/"bundle"]):
        p = subprocess.run([fx, *args],capture_output=True,text=True)
        if p.returncode:
            raise RuntimeError(p.stdout+p.stderr)
    write(draft/"scene.json",dict(version=1,id="probe",seed=1,durationTicks=60,
        camera=dict(eye=[0,1.4,2.4],target=[0,1,0],fov=46),
        environment=dict(sky=[0.1,0.2,0.3],ground=[0.14,0.2,0.24]),blocks=[],emitters=[],displays=[],
        **{"x-layers":[dict(kind="item-fx",id="tile",pack="pack",timeline="timeline.json")]}))
    write(draft/"timeline.json",dict(version=1,durationTicks=60,entities=[
        dict(id="tile",spawnTick=0,itemModel="test:probe",position=[0,1,0],brightness=dict(block=15,sky=15))]))
    write(draft/"pack/pack.mcmeta",{"pack":{"min_format":75,"max_format":75,"description":"Synthetic"}})
    write(draft/"pack/assets/test/items/probe.json",dict(model=dict(type="minecraft:model",model="test:item/probe")))
    write(draft/"pack/assets/test/models/item/probe.json",model)
    shutil.copytree(draft,out/"authored")
    pngfile=out/"authored/pack/assets/minecraft/textures/item/probe.png"
    pngfile.parent.mkdir(parents=True)
    pngfile.write_bytes(png(lambda x,y:(248,136,32,255)))
    authored_bundle(out,fx,pngfile)
    with zipfile.ZipFile(out/"bundle/resourcepack.zip") as z:
        assert all(not name.startswith("assets/minecraft/") for name in z.namelist())


def authored_bundle(out, fx, pngfile):
    # Independently verified variant with author overrides at exactly the
    # same identifiers as the mock game resources, including particle frames.
    folder = out / "owned-bundle"
    shutil.copytree(out / "bundle", folder)
    manifest = json.loads((folder / "manifest.json").read_text())
    rp = manifest["resourcePack"]
    with zipfile.ZipFile(folder / rp["path"], "a") as pack:
        pack.writestr("assets/minecraft/textures/item/probe.png", pngfile.read_bytes())
        pack.writestr("assets/minecraft/particles/end_rod.json", '{"textures":["qa_sprite"]}')
        pack.writestr("assets/minecraft/textures/particle/qa_sprite.png", png(lambda x,y:(117,81,221,255)))
        rp["entries"] = len(pack.namelist())

    def rehash(entry):
        body = (folder / entry["path"]).read_bytes()
        entry.update(size=len(body), sha1=hashlib.sha1(body).hexdigest(), sha256=hashlib.sha256(body).hexdigest())

    rehash(rp)
    for effect in manifest["effects"]:
        item = effect["playback"]
        path = folder / item["path"]
        playback = json.loads(path.read_text())
        playback["resourcePack"].update(sha1=rp["sha1"], sha256=rp["sha256"])
        write(path, playback)
        rehash(item)
    write(folder / "manifest.json",manifest)
    proc = subprocess.run([fx,"verify",folder],capture_output=True,text=True)
    if proc.returncode:
        raise RuntimeError(proc.stdout+proc.stderr)


def inventory(out):
    return {str(p.relative_to(out)):hashlib.sha256(p.read_bytes()).hexdigest()
            for d in ("project","authored","bundle","owned-bundle") for p in (out/d).rglob("*") if p.is_file()}


def check_memory_only(out, viewd, binding, env):
    # Inspect the directory *before* the owning process would remove it.
    # This catches even transient model/texture copies into the author pack.
    with tempfile.TemporaryDirectory(dir=out/"private") as temp:
        scratch = Path(temp)
        request = dict(op="load",id=42,bundle=True,effect="ribbon",path=str(out/"bundle"),
                       scratch=temp,assetsZip=binding)
        proc = subprocess.run([viewd], env=env, input=json.dumps(request)+"\n",
                              text=True,capture_output=True,timeout=30,check=True)
        reply = json.loads(proc.stdout)
        assert reply["ok"] and reply["usesResources"] and not reply["partial"]
        assert temp not in proc.stdout+proc.stderr and binding not in proc.stdout+proc.stderr
        with zipfile.ZipFile(out/"bundle/resourcepack.zip") as authored:
            original = {"pack/"+name:authored.read(name) for name in authored.namelist() if not name.endswith("/")}
        unpacked = {p.relative_to(scratch).as_posix():p.read_bytes() for p in scratch.rglob("*") if p.is_file()}
        assert unpacked == original
        write(out/"scratch-during-load.json",dict(authorFilesOnly=True,usedGameResources=True,
                                                 files=sorted(unpacked)))


def window(out, viewd, desktop):
    initial = inventory(out)
    result = {}
    shots = out / "shots"
    shots.mkdir()
    for mode in ("empty", "ready", "restart", "damaged"):
        run = out / mode
        run.mkdir()
        env = dict(os.environ, TICKSTAGE_ROOT=str(out/"runtime"), TICKSTAGE_VIEWD=str(viewd),
                   TICKSTAGE_CONFIG_DIR=str(run/"config"), TICKSTAGE_QA_CMDS=str(run/"cmds"),
                   TICKSTAGE_QA_LOG=str(run/"log"), TICKSTAGE_WINDOW="960x620",
                   HOME=str(out/"home"), XDG_CACHE_HOME=str(out/"home"))
        commands = run / "cmds"
        commands.touch()
        log = run / "log"
        calls = out / "calls"
        if mode == "ready":
            def resources(*args):
                cmd = [sys.executable, "-I", "-S", "-B", "-c",
                       "import os,sys;sys.path.insert(0,os.getcwd());from local.resources.__main__ import main;sys.exit(main())", *args]
                return json.loads(subprocess.check_output(cmd, cwd=out/"runtime", env=env))
            plan = resources("plan","--online")
            assert len(calls.read_text().splitlines())==2
            meta = plan["metadata"]["client"]
            reply = resources("prepare", "--online","--authorized","--expect-visual",
                              meta["sha1"]+":"+str(plan["remainingBytes"]))
            assert reply["ok"] and reply["visualReady"]
            assert len(calls.read_text().splitlines())==3
            check_memory_only(out,viewd,resources("resolve")["bindings"]["assetsZip"],env)
        elif mode == "restart":
            (out / "mock.zip").rename(out / "offline.bin")
        elif mode == "damaged":
            zip_path, = (out/"private/visual").glob("*.assets.zip")
            zip_path.write_bytes(b"damaged")
        before = calls.read_bytes()
        proc = subprocess.Popen([desktop, out/"bundle","--effect","ribbon","--tick","9"],
                              cwd=out/"runtime",env=env,stdin=subprocess.DEVNULL,
                              stdout=(run/"stdout").open("wb"),stderr=(run/"stderr").open("wb"))
        sequence = 0

        def command(cmd, **kwargs):
            nonlocal sequence
            sequence += 1
            with commands.open("a") as stream:
                print(json.dumps(dict(kwargs,cmd=cmd,id=sequence)), file=stream)
            until = time.monotonic()+20
            while time.monotonic()<until:
                if log.exists():
                    for line in log.read_text().splitlines():
                        try:
                            row=json.loads(line)
                        except ValueError:
                            continue
                        if row.get("id")==sequence and row.get("cmd")==("capture_done" if cmd=="capture" else cmd):
                            assert row["ok"] or cmd=="confirm",row
                            return row
                assert proc.poll() is None, (mode,cmd,"window closed")
                time.sleep(.04)
            raise TimeoutError(cmd)

        def wait(test):
            for _ in range(100):
                state = command("state")["state"]
                if test(state):
                    return state
                assert not state.get("delivery",{}).get("problem"),state
            raise TimeoutError(state)

        def shot(name):
            time.sleep(.18)
            command("capture",path=str(shots/(name+".png")))

        def at(t):
            return wait(lambda s:s["hasFrame"] and s["accepted"]==s["frameRev"]>0 and s["frameTick"]==t)

        try:
            frame = at(9)
            active = mode in ("ready","restart")
            assert frame["usesResources"] == active and frame["delivery"]["partial"] != active
            assert frame["delivery"]["effect"]=="ribbon" and frame["tick"]==9
            shot({"empty":"01-empty","ready":"04-ready","restart":"09-offline","damaged":"10-damaged"}[mode])
            if mode=="empty":
                command("resource_info")
                wait(lambda s:"Mojang" in s.get("confirm",{}).get("body",""))
                shot("02-consent")
                assert not command("confirm",label="我有使用权，查询大小")["ok"]
                command("confirm",label="取消")
            if mode=="ready":
                command("tick",t=22)
                at(22)
                shot("05-particles")
                command("tick",t=9)
                assert at(9)["delivery"]["cacheHits"]>0
                command("orbit",dx=95,dy=15)
                wait(lambda s:s["camTouched"] and s["frameCam"]["eye"][0]<-0.1)
                shot("06-orbit")
                command("play")
                shot("06-play")
                wait(lambda s:s["playing"] and s["frameTick"]>10)
                command("pause")
                command("open",path=str(out/"bundle"),effect="second",tick=24)
                assert at(24)["delivery"]["effect"]=="second"
                shot("07-second")
            if mode in ("empty","ready"):
                for project in ("project","authored"):
                    command("open",path=str(out/project),tick=9)
                    draft = wait(lambda s:"delivery" not in s and s["frameTick"]==9 and s["hasFrame"] and s["frameRev"]==s["accepted"]>0 and project in s["doc"]["path"])
                    assert draft["usesResources"]==(active and project=="project")
                    shot(("03-" if mode=="empty" else "08-")+project+"-"+mode)
            if mode=="damaged":
                command("resource_info")
                wait(lambda s:"资源损坏" in s.get("confirm",{}).get("body",""))
                shot("11-repair")
                command("confirm",label="取消")
            command("quit")
            assert proc.wait(timeout=10)==0
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=10)
        assert before==calls.read_bytes(), "unrequested transport"
        assert inventory(out)==initial, "project or bundle changed"
        assert not list(out.rglob(".tickstage-view-*")), "scratch not cleaned"
        for p in run.rglob("*"):
            if p.is_file():
                data = p.read_bytes()
                assert str(out/"private").encode() not in data and b".tickstage-view-" not in data
        result[mode]=dict(usesResources=frame["usesResources"],partial=frame["delivery"]["partial"],
                          transferCalls=len(before.splitlines()),inputFilesUnchanged=True,noScratch=True)
        print(mode,result[mode],flush=True)
    def equal(first, second):
        return (shots/first).read_bytes()==(shots/second).read_bytes()
    assert equal("04-ready.png","09-offline.png")
    assert equal("01-empty.png","10-damaged.png")
    assert equal("03-authored-empty.png","08-authored-ready.png")
    assert not equal("01-empty.png","04-ready.png")
    assert not equal("03-project-empty.png","08-project-ready.png")
    write(out/"checks.json",result)
    write(out/"original-and-final.json",initial)


if __name__ == "__main__":
    mode, dest, fx, *args = sys.argv[1:]
    dest = Path(dest).resolve()
    fixtures(dest,Path(fx).resolve())
    if mode == "window":
        window(dest,*[Path(x).resolve() for x in args])
