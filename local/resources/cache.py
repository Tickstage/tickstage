"""Version selection is a single commit after all requested objects verify."""
from .assets import REGISTRY, closure, key, visual_zip
from .official import (DATA, META, OBJECTS, VERSION, digest, download,
                       json_object, metadata, request, require, sha256, sound_object)
from .storage import Store, user_root

CATALOG = f"versions/{VERSION}/catalog.json"
ACTIVE = f"versions/{VERSION}/active.json"


def visual_path(meta):
    return f"visual/{meta['client']['sha1']}.assets.zip"


def index_path(meta):
    return f"assets/indexes/{meta['assetIndex']['sha1']}.json"


def object_path(info):
    h = info["sha1"]
    return f"assets/objects/{h[:2]}/{h}"


class Cache:
    def __init__(self):
        self.store = Store(user_root())
        self.transport = request
        self.received = 0

    def _request(self, url, limit):
        status, location, body = self.transport(url, limit)
        self.received += len(body)
        return status, location, body

    def _get(self, path, info, host, online):
        raw = self.store.blob(path, info)
        if raw is None and online:
            self.store.put(path, download(self._request, info, host))
            raw = self.store.blob(path, info)
            require(raw is not None, "落盘后资源校验失败", "integrity")
        return raw

    def _sounds(self, meta, keys, online=False, prepare=False):
        index = meta["assetIndex"]
        raw = self._get(index_path(meta), index, META, online)
        if raw is None:
            return dict(ready=False, missing="assetIndex", remainingBytes=None)
        objects = json_object(raw).get("objects")
        require(isinstance(objects, dict), "索引缺少 objects")
        # VanillaIndex later uses hashes as path components, including unrequested entries.
        for entry in objects.values():
            require(isinstance(entry, dict), "索引对象错误")
            digest(entry.get("hash"))
        registry = sound_object(objects, REGISTRY)
        reg = self._get(object_path(registry), registry, OBJECTS, online)
        if reg is None:
            return dict(ready=False, missing=REGISTRY, remainingBytes=None)
        events, files = closure(keys, json_object(reg), objects)
        unique = {}
        for obj in files.values():
            h = obj["sha1"]
            require(unique.setdefault(h, obj) == obj, "相同声音哈希对应不同大小")
        remaining = 0
        for obj in unique.values():
            if self._get(object_path(obj), obj, OBJECTS, prepare and online) is None:
                remaining += obj["size"]
        return dict(ready=remaining == 0, events=events, files=files,
                    registry=registry, remainingBytes=remaining,
                    objectBytes=sum(o["size"] for o in unique.values()))

    def _bindings(self, active, keys):
        """Purely offline. Never return an uncommitted or damaged dependency."""
        result = dict(visualReady=False, audioReady=False, localOnly=True, audioEnv={})
        if active is None:
            return result
        meta = active["metadata"]
        path = visual_path(meta)
        if self.store.blob(path, source=meta["client"]["sha1"]) is not None:
            result.update(visualReady=True, assetsZip=str(self.store.path(path)))
        prepared = active["sounds"]
        result["preparedSounds"] = prepared
        if prepared and set(keys).issubset(active["events"]):
            audio = self._sounds(meta, keys or prepared)
            if audio["ready"]:
                result.update(audioReady=True, audioEnv={
                    "STUDIO_AUDIO_ASSETS_ROOT": str(self.store.path("assets")),
                    "STUDIO_AUDIO_ASSET_INDEX": str(self.store.path(index_path(meta))),
                }, soundsJson=str(self.store.path(object_path(audio["registry"]))))
        return result

    def run(self, action="status", sounds=(), *, online=False, authorized=False, expect_visual=None):
        require(action in ("status", "resolve", "plan", "prepare"), "不支持该操作", "usage")
        keys = sorted({key(s) for s in sounds})
        self.received = 0
        if action in ("status", "resolve"):
            require(not online, "此操作仅支持离线读取", "usage")
            return self._status(keys, action == "resolve")
        if online:
            require(authorized or (action == "plan" and not keys),
                    "仅在用户有权获取并主动请求时传入 --authorized", "authorization_required")
            with self.store.writer():
                return self._plan(keys, online, action == "prepare", expect_visual)
        require(action != "prepare", "准备资源需要显式 --online 和 --authorized", "offline")
        return self._plan(keys, False, False)

    def _status(self, keys, resolve):
        active = self.store.load(ACTIVE)
        catalog = self.store.load(CATALOG)
        bindings = self._bindings(active, keys)
        damaged = (active is None and self.store.path(ACTIVE).exists()) or (
            active is not None and not bindings["visualReady"])
        audio_damaged = bool(active and active["sounds"] and set(keys).issubset(active["events"])
                             and not bindings["audioReady"])
        ready = bindings["visualReady"] and (not keys or bindings["audioReady"])
        state = "ready" if ready else "missing"
        if damaged or audio_damaged:
            state = "degraded" if ready else "damaged"
        result = dict(state=state, ready=ready, visualReady=bindings["visualReady"],
                      audioReady=bindings["audioReady"], preparedSounds=bindings.get("preparedSounds", []),
                      metadata=active["metadata"] if active else catalog, receivedBytes=0)
        if resolve:
            result["bindings"] = bindings
        return result

    def _plan(self, keys, online, prepare, expect_visual=None):
        active = self.store.load(ACTIVE)
        meta = self.store.load(CATALOG) or (active and active["metadata"])
        # Desktop consent covers the exact visual download just displayed, even
        # if another process refreshed the catalog or removed a cached object.
        if expect_visual is not None:
            require(prepare and not keys and meta, "请重新确认下载大小", "changed")
        if online and (not prepare or meta is None):
            meta = metadata(self._request)
            if self.store.load(CATALOG) != meta:
                self.store.save(CATALOG, meta)
        if not meta:
            return dict(state="metadata_missing", ready=False, remainingBytes=None, receivedBytes=0)
        # Preserve already selected events when adding more sounds to the same index.
        previous, events = [], []
        if active and active["metadata"]["assetIndex"] == meta["assetIndex"]:
            previous, events = active["sounds"], active["events"]
        selected = sorted(set(previous).union(keys)) if keys else []
        audio = (self._sounds(meta, selected, online, prepare)
                 if selected else dict(ready=True, remainingBytes=0))
        path = visual_path(meta)
        visual = self.store.blob(path, source=meta["client"]["sha1"]) is not None
        if expect_visual is not None:
            client = meta["client"]
            require(expect_visual == f"{client['sha1']}:{0 if visual else client['size']}",
                    "资源清单或下载大小已变化，请重新确认", "changed")
        if prepare and not visual:
            client = download(self._request, meta["client"], DATA)
            self.store.put(path, visual_zip(client), sourceSha1=meta["client"]["sha1"],
                           sourceSha256=sha256(client))
            visual = self.store.blob(path, source=meta["client"]["sha1"]) is not None
        ready = visual and audio["ready"]
        if prepare:
            require(ready, "未能验证全部资源", "integrity")
            state = dict(metadata=meta, sounds=selected or previous, events=audio.get("events", events))
            if state != active:
                self.store.save(ACTIVE, state)
            result = self._status(keys, False)
        else:
            remaining = audio["remainingBytes"]
            if remaining is not None and not visual:
                remaining += meta["client"]["size"]
            result = dict(state="planned", metadata=meta, visualCached=visual,
                          requestedSounds=selected, audio=audio, remainingBytes=remaining,
                          active=bool(active and active["metadata"] == meta and self._status(keys, False)["ready"]))
        result["receivedBytes"] = self.received
        return result
