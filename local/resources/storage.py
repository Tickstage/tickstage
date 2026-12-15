"""Private, atomic cache files. No caller-selected destination in the CLI."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile

from .official import MIB, ResourceError, json_object, require, sha256


def user_root():
    if os.name == "nt":
        base = Path(os.environ["LOCALAPPDATA"])
    else:
        import pwd
        home = Path(pwd.getpwuid(os.getuid()).pw_dir)
        base = home / ("Library/Caches" if sys.platform == "darwin" else ".cache")
    root = base / "Tickstage" / "resources-v1"
    require(root.is_absolute() and (os.name == "nt" or root.resolve().is_relative_to(home.resolve()))
            and not root.resolve().is_relative_to(Path(__file__).resolve().parents[2]),
            "缓存必须位于项目外的本机用户目录", "unsafe_cache")
    return root


def encode(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()


class Store:
    def __init__(self, root):
        self.root = root

    def path(self, rel, create=False):
        path = self.root / rel
        require(path.is_relative_to(self.root) and ".." not in path.parts, "非法缓存路径", "unsafe_cache")
        current = self.root
        for part in ("", *path.relative_to(self.root).parts):
            current = current / part
            require(not current.is_symlink() and not getattr(current, "is_junction", lambda: False)(),
                    "拒绝缓存链接", "unsafe_cache")
            if create and current != path:
                current.mkdir(mode=0o700, parents=current == self.root, exist_ok=True)
        return path

    @contextlib.contextmanager
    def writer(self):
        with self.path("writer.lock", True).open("a+b") as lock:
            try:
                if os.name == "nt":
                    import msvcrt
                    lock.seek(0)
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    import fcntl
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError as exc:
                raise ResourceError("busy", "另一个资源准备任务正在运行") from exc
            yield

    def write(self, rel, data):
        path = self.path(rel, True)
        temp = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
        tmp = Path(temp.name)
        try:
            with temp:
                temp.write(data)
                temp.flush()
                os.fsync(temp.fileno())
            os.replace(tmp, path)
        finally:
            tmp.unlink(missing_ok=True)

    def read(self, rel, limit):
        path = self.path(rel)
        if not path.is_file() or path.stat().st_size > limit:
            return None
        with path.open("rb") as f:
            return f.read(limit + 1)

    def save(self, rel, obj):
        self.write(rel, encode(dict(data=obj, sha256=sha256(encode(obj)))))

    def load(self, rel):
        raw = self.read(rel, 2 * MIB)
        if not raw:
            return None
        try:
            record = json_object(raw)
            obj = record.get("data")
            if isinstance(obj, dict) and sha256(encode(obj)) == record.get("sha256"):
                return obj
        except (ResourceError, ValueError, RecursionError):
            pass
        return None

    def blob(self, rel, expected=None, *, source=None):
        receipt = self.load(rel + ".json.sha256")
        if not receipt or (source and receipt.get("sourceSha1") != source):
            return None
        length = receipt.get("size")
        if type(length) is not int or not 0 < length <= 256 * MIB:
            return None
        if expected and length != expected["size"]:
            return None
        raw = self.read(rel, length)
        if not raw or len(raw) != length or sha256(raw) != receipt.get("sha256"):
            return None
        if expected and hashlib.sha1(raw).hexdigest() != expected["sha1"]:
            return None
        return raw

    def put(self, rel, data, **extra):
        self.write(rel, data)
        self.save(rel + ".json.sha256", dict(size=len(data), sha256=sha256(data), **extra))
