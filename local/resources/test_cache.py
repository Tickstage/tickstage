"""All bytes are synthetic. Network and the production cache are replaced before use."""
import contextlib
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zipfile
import zlib

from . import Cache, ResourceError
from .__main__ import main
from .assets import REGISTRY, visual_zip
from .cache import ACTIVE, CATALOG
from .official import DATA, MANIFEST, META, OBJECTS, VERSION, fetch
from .storage import encode

ROOT = Path(__file__).resolve().parents[2]
FX = ROOT / "target/release/studio-fx"


def png():
    def chunk(tag, body):
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"\0\x13\x57\xcc\xff")) + chunk(b"IEND", b""))


def archive(extra=None):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("version.json", encode(dict(id=VERSION, pack_version={"resource_major": 75}, unused=1)))
        z.writestr("assets/minecraft/models/item/generated.json", b'{"credit":"only in synthetic cache"}')
        z.writestr("assets/minecraft/particles/spark.json", b'{"textures":["demo"]}')
        z.writestr("assets/minecraft/textures/particle/demo.png", png())
        z.writestr("assets/minecraft/textures/particle/demo.png.mcmeta", b"{}")
        for name in ("unused.class", "META-INF/MANIFEST.MF", "assets/minecraft/shaders/bad.fsh",
                     "assets/minecraft/models/unwanted.class", "data/foo.json"):
            z.writestr(name, b"discard")
        if extra:
            z.writestr(extra, b"{}")
    return buf.getvalue()


def sha1(data):
    return hashlib.sha1(data).hexdigest()


class Server:
    def __init__(self):
        self.urls, self.calls, self.responses = {}, [], {}
        registry = {
            "tone": {"sounds": ["demo/a", {"name": "minecraft:sub", "type": "event"}]},
            "sub": {"sounds": [{"name": "demo/b"}, "demo/alias"]},
            "unused": {"sounds": ["demo/c"]},
            "cycle": {"sounds": [{"type": "event", "name": "cycle"}]},
            "broken": {"sounds": ["no/file"]},
        }
        self.raw = {REGISTRY: encode(registry), "minecraft/sounds/demo/a.ogg": b"OggSalpha",
                    "minecraft/sounds/demo/b.ogg": b"OggSbeta", "minecraft/sounds/demo/alias.ogg": b"OggSalpha",
                    "minecraft/sounds/demo/c.ogg": b"OggSgamma"}
        objects = {}
        self.objects = {}
        for path, data in self.raw.items():
            h = sha1(data)
            objects[path] = {"hash": h, "size": len(data)}
            url = f"https://{OBJECTS}/{h[:2]}/{h}"
            self.urls[url] = data
            self.objects[path] = url
        self.index = self.add(encode(dict(objects=objects)), "29.json")
        self.index.update(id="29", totalSize=999999)
        self.client = self.add(archive(), "client.jar")
        self.publish()

    def add(self, data, name):
        h = sha1(data)
        host = f"{DATA}/v1/objects" if name == "client.jar" else f"{META}/v1/packages"
        url = f"https://{host}/{h}/{name}"
        self.urls[url] = data
        return dict(sha1=h, size=len(data), url=url)

    def publish(self):
        version = dict(type="release", id=VERSION, downloads={"client": self.client}, assetIndex=self.index)
        self.version = self.add(encode(version), VERSION + ".json")
        self.urls[MANIFEST] = encode(dict(versions=[dict(self.version, type="release", id=VERSION)]))

    def __call__(self, url, limit):
        self.calls.append(url)
        if url in self.responses:
            return self.responses[url]
        return 200, None, self.urls[url]


def setUpModule():
    global QA
    (ROOT / "out").mkdir(exist_ok=True)
    QA = Path(tempfile.mkdtemp(prefix="resource-cache-tests.", dir=ROOT / "out"))
    print("QA", QA)


class Tests(unittest.TestCase):
    def setUp(self):
        self.dir = QA / self._testMethodName
        self.root = self.dir / "cache"
        self.server = Server()
        for name, value in (("user_root", lambda: self.root), ("request", self.server)):
            mock = patch("local.resources.cache." + name, value)
            mock.start()
            self.addCleanup(mock.stop)
        guard = patch("socket.create_connection", side_effect=AssertionError("unexpected network"))
        guard.start()
        self.addCleanup(guard.stop)
        self.cache = Cache()

    def prepare(self, *sounds):
        return self.cache.run("prepare", sounds, online=True, authorized=True)

    def resolve(self, *sounds):
        return self.cache.run("resolve", sounds)["bindings"]

    def cli(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = main(args)
        result = json.loads(out.getvalue())
        self.assertEqual(code == 0, result["ok"])
        return result

    def test_offline_and_consent(self):
        self.assertEqual(self.cli("status")["state"], "missing")
        self.assertFalse(self.resolve("tone")["audioEnv"])
        self.assertEqual(self.cli("plan")["state"], "metadata_missing")
        self.assertEqual(self.cli("prepare")["code"], "offline")
        self.assertEqual(self.cli("prepare", "--online")["code"], "authorization_required")
        self.assertEqual(self.cli("plan", "--online", "--sound", "tone")["code"], "authorization_required")
        for args in (("resolve", "--online"), ("status", "--version", "../bad"), ("prepare", "--on")):
            self.assertEqual(self.cli(*args)["code"], "usage")
        self.assertFalse(self.server.calls)
        self.assertFalse(self.root.exists())

    def test_desktop_confirmation_pins_size_and_version(self):
        command = ("prepare", "--online", "--authorized", "--expect-visual")
        client = self.server.client
        expected = f"{client['sha1']}:{client['size']}"
        self.assertEqual(self.cli(*command, expected)["code"], "changed")
        self.assertFalse(self.server.calls)
        self.cli("plan", "--online")
        self.server.calls.clear()
        for value in (f"{client['sha1']}:0", "0" * 40 + ":" + str(client["size"])):
            self.assertEqual(self.cli(*command, value)["code"], "changed")
        self.assertEqual(self.cli(*command, expected, "--sound", "tone")["code"], "usage")
        self.assertFalse(self.server.calls)
        self.assertTrue(self.cli(*command, expected)["visualReady"])
        self.assertEqual(self.server.calls, [client["url"]])
        self.server.calls.clear()
        self.assertTrue(self.cli(*command, f"{client['sha1']}:0")["visualReady"])
        self.assertFalse(self.server.calls)

    def test_plan_then_visual_only(self):
        plan = self.cli("plan", "--online")
        self.assertEqual(self.server.calls, [MANIFEST, self.server.version["url"]])
        self.assertEqual(plan["remainingBytes"], self.server.client["size"])
        self.assertEqual(plan["metadata"]["assetIndex"], self.server.index)
        self.assertEqual(self.cli("plan")["receivedBytes"], 0)
        self.assertIsNone(self.cli("plan", "--sound", "tone")["remainingBytes"])
        self.assertTrue(self.cli("prepare", "--online", "--authorized")["ready"])
        self.assertEqual(len(self.server.calls), 3)
        self.assertEqual(self.prepare()["receivedBytes"], 0)
        path = Path(self.resolve()["assetsZip"])
        self.assertEqual(path.suffix, ".zip")
        with zipfile.ZipFile(path) as z:
            self.assertEqual(len(z.namelist()), 5)
            self.assertEqual(json.loads(z.read("version.json")), {"id": VERSION, "pack_version": {"resource_major": 75}})
            self.assertTrue(all(i.external_attr >> 16 & 0o111 == 0 for i in z.infolist()))
            self.assertEqual(z.read("assets/minecraft/textures/particle/demo.png"), png())
        self.assertFalse(list(self.root.rglob("*.jar")))
        self.assertFalse(any(b"discard" in p.read_bytes() for p in self.root.rglob("*") if p.is_file()))
        self.assertEqual(len(self.server.calls), 3)

    def test_plan_scoped_sound_and_hit(self):
        plan = self.cache.run("plan", ["minecraft:tone"], online=True, authorized=True)
        self.assertEqual(plan["audio"]["events"], ["sub", "tone"])
        self.assertEqual(len(plan["audio"]["files"]), 3)
        self.assertEqual(plan["remainingBytes"], self.server.client["size"] + len(b"OggSalphaOggSbeta"))
        self.assertEqual(self.server.calls[2:], [self.server.index["url"], self.server.objects[REGISTRY]])
        self.assertFalse(self.resolve("tone")["audioReady"])
        self.assertTrue(self.prepare("tone")["audioReady"])
        self.assertTrue(self.resolve("sub")["audioReady"])
        self.assertFalse(self.resolve("unused")["audioEnv"])
        self.assertEqual(self.cache.run("plan", ["tone"])["remainingBytes"], 0)
        self.assertNotIn(self.server.objects["minecraft/sounds/demo/c.ogg"], self.server.calls)
        self.assertEqual(len(self.server.calls), 7)
        self.assertEqual(self.prepare("minecraft:tone")["receivedBytes"], 0)
        self.assertEqual(self.prepare("unused")["receivedBytes"], len(b"OggSgamma"))
        self.assertTrue(self.resolve("tone", "unused")["audioReady"])
        self.assertEqual(len(self.server.calls), 8)

    def test_existing_audio_reader(self):
        from audio.studio_audio.resources import Library, VanillaIndex
        self.prepare("tone")
        env = self.resolve("tone")["audioEnv"]
        layer = VanillaIndex(env["STUDIO_AUDIO_ASSETS_ROOT"], env["STUDIO_AUDIO_ASSET_INDEX"])
        lib = Library([layer])
        self.assertFalse(lib.load_diags)
        self.assertEqual(lib.weight("minecraft:tone"), 3)
        for name in ("a", "b", "alias"):
            _, rel, data = lib.find_file("minecraft:demo/" + name)
            self.assertEqual(data, self.server.raw[rel])

    def test_corruption_and_recovery(self):
        self.prepare("tone")
        bindings = self.resolve("tone")
        path = Path(bindings["assetsZip"])
        path.write_bytes(b"X" * path.stat().st_size)
        self.assertEqual(self.cli("status")["state"], "damaged")
        self.assertNotIn("assetsZip", self.resolve())
        self.assertTrue(self.resolve("tone")["audioReady"])
        self.assertEqual(self.prepare("tone")["receivedBytes"], self.server.client["size"])
        h = sha1(b"OggSbeta")
        audio = self.root / "assets/objects" / h[:2] / h
        audio.write_bytes(b"OggSfake")
        self.assertEqual(self.cli("status")["state"], "degraded")
        self.assertFalse(self.resolve("tone")["audioEnv"])
        self.assertTrue(self.resolve()["visualReady"])
        self.assertEqual(self.prepare("tone")["receivedBytes"], len(b"OggSbeta"))
        (self.root / ACTIVE).write_bytes(b"{}")
        self.assertFalse(self.resolve()["visualReady"])
        self.assertEqual(self.prepare("tone")["receivedBytes"], 0)
        (self.root / CATALOG).write_bytes(b"bad")
        self.assertEqual(self.prepare("tone")["receivedBytes"], 0)

    def test_local_sha256_and_registry_repair(self):
        self.prepare("tone")
        bindings = self.resolve("tone")
        path = Path(bindings["soundsJson"])
        receipt = str(path.relative_to(self.root)) + ".json.sha256"
        self.cache.store.save(receipt, {"sha256": "0" * 64, "size": path.stat().st_size})
        self.assertEqual(self.cli("status", "--sound", "tone")["state"], "damaged")
        self.assertFalse(self.resolve("tone")["audioReady"])
        self.assertEqual(self.prepare("tone")["receivedBytes"], path.stat().st_size)
        index = Path(bindings["audioEnv"]["STUDIO_AUDIO_ASSET_INDEX"])
        index.write_bytes(b"corrupt")
        self.server.calls.clear()
        self.cli("plan", "--online")
        self.assertEqual(self.server.calls, [MANIFEST, self.server.version["url"]])
        self.assertEqual(self.prepare("tone")["receivedBytes"], self.server.index["size"])

    def test_writer_lock_does_not_block_reads(self):
        self.prepare()
        with self.cache.store.writer():
            self.assertTrue(self.resolve()["visualReady"])
            self.assertEqual(self.cli("prepare", "--online", "--authorized")["code"], "busy")

    def test_invalid_new_index_keeps_previous_selection(self):
        self.prepare("tone")
        before = (self.root / ACTIVE).read_bytes()
        obj = json.loads(self.server.urls[self.server.index["url"]])
        obj["objects"]["unused"] = {"hash": "../bad", "size": 22}
        self.server.index = self.server.add(encode(obj), "29.json")
        self.server.index.update(id="29", totalSize=999999)
        self.server.publish()
        self.assertEqual(self.cli("plan", "--online")["metadata"]["assetIndex"], self.server.index)
        with self.assertRaises(ResourceError):
            self.prepare("tone")
        self.assertEqual((self.root / ACTIVE).read_bytes(), before)
        self.assertTrue(self.resolve("tone")["audioReady"])

    def test_failed_extension_does_not_activate(self):
        self.prepare("unused")
        before = (self.root / ACTIVE).read_bytes()
        url = self.server.objects["minecraft/sounds/demo/b.ogg"]
        self.server.responses[url] = 403, None, b""
        self.assertEqual(self.cli("prepare", "--online", "--authorized", "--sound", "tone")["code"],
                         "authorization_required")
        self.assertEqual((self.root / ACTIVE).read_bytes(), before)
        self.assertTrue(self.resolve("unused")["audioReady"])
        self.assertFalse(self.resolve("tone")["audioEnv"])
        self.server.responses.clear()
        self.assertEqual(self.prepare("tone")["receivedBytes"], len(b"OggSbeta"))

    def test_bad_sound_references(self):
        for k in ("cycle", "broken", "unknown", "other:test", "../escape"):
            with self.subTest(k=k), self.assertRaises(ResourceError):
                self.prepare(k)
        self.assertNotIn(self.server.client["url"], self.server.calls)
        self.assertFalse((self.root / ACTIVE).exists())

    def test_redirect_guards(self):
        for location in ("http://" + META + "/x", "https://example.invalid/x", "//example.invalid/x",
                         f"https://{META}@example.invalid/x", f"https://{META}:8080/x",
                         f"https://{DATA}/client.jar", "file:///tmp/a", "https://127.0.0.1/x"):
            self.server.responses[MANIFEST] = 302, location, b""
            with self.subTest(location=location), self.assertRaises(ResourceError):
                fetch(self.server, MANIFEST, META, 10000)
        self.assertEqual(set(self.server.calls), {MANIFEST})
        self.server.responses[MANIFEST] = 307, "/allowed", b""
        self.server.urls[f"https://{META}/allowed"] = b"ok"
        self.assertEqual(fetch(self.server, MANIFEST, META, 8), b"ok")
        self.server.responses[MANIFEST] = 302, MANIFEST, b""
        with self.assertRaises(ResourceError):
            fetch(self.server, MANIFEST, META, 8)

    def test_bad_host_in_metadata(self):
        self.server.client["url"] = "https://piston-data.mojang.com.invalid/x"
        self.server.publish()
        self.assertEqual(self.cli("plan", "--online")["code"], "source_denied")
        self.assertEqual(self.server.calls, [MANIFEST, self.server.version["url"]])
        self.assertFalse((self.root / CATALOG).exists())

    def test_hash_and_length_checks(self):
        url = self.server.client["url"]
        real = self.server.urls[url]
        for bad in (real + b"x", real[:-1], b"x" * len(real)):
            self.server.urls[url] = bad
            self.assertEqual(self.cli("prepare", "--online", "--authorized")["code"], "integrity")
            self.assertFalse((self.root / ACTIVE).exists())
        self.server.urls[self.server.version["url"]] = b"{}"
        self.assertEqual(self.cli("plan", "--online")["code"], "integrity")

    def test_zip_paths_and_cache_symlinks(self):
        with self.assertRaises(ResourceError):
            visual_zip(archive("assets/minecraft/models/../unsafe.json"))
        self.root.mkdir(parents=True)
        (self.root / "visual").symlink_to(self.dir, target_is_directory=True)
        self.assertEqual(self.cli("prepare", "--online", "--authorized")["code"], "unsafe_cache")
        self.assertFalse(list(self.dir.glob("*.zip")))

    @unittest.skipUnless(FX.is_file(), "需已有本机 studio-fx")
    def test_packer_reads_zip_and_only_exports_references(self):
        self.prepare("tone")
        binding = self.resolve("tone")
        source = self.dir / "synthetic.fx.json"
        bundle = self.dir / "bundle"
        model = {"parent": "minecraft:item/generated", "textures": {"layer0": "minecraft:particle/demo"}}
        (self.dir / "demo.json").write_bytes(encode(model))
        source.write_bytes(encode({
            "format": "studio-fx-source", "formatVersion": 1, "id": "probe", "version": "0.1.0",
            "namespace": "testing", "durationTicks": 5, "anchor": {"mode": "caster", "followYaw": False},
            "models": [{"id": "m", "model": "demo.json"}],
            "entities": [{"id": "e", "model": "m", "spawnTick": 0, "despawnTick": 5,
                          "keyframes": [{"tick": 0, "translation": [0, 0, 0]}]}],
            "sounds": [{"tick": 0, "sound": "minecraft:tone"}]
        }))
        for args in (["build", source, "--out", bundle], ["verify", bundle]):
            proc = subprocess.run([FX, *args, "--client-jar", binding["assetsZip"],
                                   "--vanilla-sounds", binding["soundsJson"]], capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            result = json.loads(proc.stdout)
            (self.dir / (args[0] + ".json")).write_text(proc.stdout)
            self.assertTrue(result["ok"])
        check = json.loads((bundle / "manifest.json").read_text())["vanillaCheck"]
        self.assertEqual((check["version"], check["resourceMajor"], check["soundsChecked"], check["unverified"]),
                         (VERSION, 75, True, []))
        packs = list(bundle.rglob("*.zip"))
        self.assertEqual(len(packs), 1)
        with zipfile.ZipFile(packs[0]) as pack:
            self.assertFalse(any(n.startswith("assets/minecraft/") for n in pack.namelist()))
            for name in pack.namelist():
                self.assertNotIn(png(), pack.read(name))
                self.assertNotIn(b"only in synthetic cache", pack.read(name))
        for path in bundle.rglob("*"):
            if path.is_file():
                self.assertNotIn(str(self.root).encode(), path.read_bytes())


if __name__ == "__main__":
    unittest.main()
