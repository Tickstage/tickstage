"""在仓库根运行 python3 -B desktop/macos/build.py，产物在新的 out/macos-*/Tickstage.app。
离线构建需要本机 Xcode 命令行工具、预热的 Go/Rust 缓存、Node 24+ 和 agent 已安装的锁定依赖。
"""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BACKENDS = {"tickstage-project": "crates/project", "tickstage-viewd": "desktop/viewd", "studio-director": "combat/director",
            "studio-fx": "delivery/packer"}
BINARIES = ["Tickstage", "tickstage-desktop", *BACKENDS]
SAMPLES = """
fixtures/core/minimal.json fixtures/core/showcase.json
examples/effects/astral-lotus.ts examples/effects/frost-bloom.ts examples/effects/copper-bell.ts
examples/projects/lantern-orbit/tickstage.project.json
examples/projects/lantern-orbit/cameras/front.json examples/projects/lantern-orbit/cameras/orbit.json
examples/projects/lantern-orbit/scene/base.json examples/projects/lantern-orbit/scene/embers.json
examples/projects/lantern-orbit/scene/pulse.json examples/projects/lantern-orbit/variants/storm-spiral.json
examples/layers/star-rite.json examples/choreography/star_rite.json
examples/layers/prism-ward.json examples/models/prism_ward.bbmodel examples/models/prism_ward.events.json
examples/combat/bramble-gate.replay.json examples/director/visuals.bramble_gate.json
examples/director/stage.bramble_gate.json examples/director/shots/auto_full.json
""".split()
RUNTIME = ["desktop/stage.ts", "agent/src/backend.ts", "agent/src/revisions.ts", "desktop/compose.ts", "schemas/v1/project.schema.json"]
RUNTIME += [f"agent/src/{s}.ts" for s in "project jsonpos util".split()]
RUNTIME += [f"sdk/src/{s}.ts" for s in
            "builder cli delivery display effect index loader math params rig rng source synchronous types validate motion/check motion/path motion/follow motion/timeline".split()]
RUNTIME += [f"sdk/src/author/{s}.ts" for s in
            "project atlas atlas-pack atlas-png model model-common model-animation optimize".split()]
RUNTIME += [f"local/resources/{s}.py" for s in "__init__ __main__ assets cache official storage".split()]


def run(*cmd, **kw):
    print("+", *cmd, flush=True)
    return subprocess.run(cmd, check=True, **kw)


def fresh(prefix):
    out = ROOT / "out"
    out.mkdir(exist_ok=True)
    if out.is_symlink():
        raise ValueError("out 不能是符号链接")
    return Path(tempfile.mkdtemp(prefix=prefix, dir=out))


def source(name):
    p = ROOT / name
    if not p.is_file() or p.resolve() != p or not p.is_relative_to(ROOT):
        raise ValueError(f"缺文件或路径含符号链接：{name}")
    return p.read_bytes()


def dependencies():
    for key in ("NODE_OPTIONS", "NODE_PATH", "NODE_COMPILE_CACHE"):
        os.environ.pop(key, None)
    # 项目合成只用 Ajv 的同步 draft-07 实现。只取实际加载的 CommonJS 文件及其许可证。
    code = """if (+process.versions.node.split('.')[0] < 24) throw Error('需要 Node 24+');
require('./node_modules/ajv'); console.log(JSON.stringify(Object.keys(require.cache)))"""
    files = json.loads(subprocess.check_output(["node", "-e", code], cwd=ROOT / "agent"))
    base = "agent/node_modules/"
    lock = json.loads(source("agent/package-lock.json"))["packages"]
    packages = {"ajv", "fast-deep-equal", "fast-uri", "json-schema-traverse"}
    for package in sorted(packages):
        folder = base + package + "/"
        meta = json.loads(source(folder + "package.json"))
        if meta["version"] != lock["node_modules/" + package]["version"]:
            raise ValueError(f"{package} 版本和 agent/package-lock.json 不一致")
        # 不带开发依赖、脚本或构建机元数据。
        info = {k: meta[k] for k in ("name", "version", "main", "type") if k in meta}
        yield folder + "package.json", json.dumps(info).encode()
        yield folder + "LICENSE", source(folder + "LICENSE")
    for f in files:
        name = Path(f).relative_to(ROOT / base)
        if name.parts[0] not in packages or name.suffix not in (".js", ".json"):
            raise ValueError(f"意外的 Node 依赖：{name}")
        yield base + str(name), source(base + str(name))


def digest(files):
    h = hashlib.sha256()
    for name, data in sorted(files.items()):
        h.update(name.encode() + b"\0" + hashlib.sha256(data).digest())
    return h.hexdigest()


def resources():
    runtime = {s: source(s) for s in RUNTIME}
    deps = dict(dependencies())
    # 固定文件名与内容，依赖升级须重新检查实际入包的文件。
    if digest(deps) != "350efbdec7e729a3b32c953c0d497b6841dda9d787e61e5ff841630fd829f5bb":
        raise ValueError("需复核 Ajv 运行时文件：" + digest(deps))
    runtime.update(deps)
    runtime["package.json"] = b'{"type":"module"}'
    samples = {s: source(s) for s in SAMPLES}
    return runtime, samples


def compile_programs(out, mac):
    env = dict(os.environ, TMPDIR=str(out), GOCACHE=str(out / "go-cache"), GOPROXY="off",
               GOSUMDB="off", GOWORK="off", GOFLAGS="", GOTOOLCHAIN="local", GONOPROXY="none",
               CARGO_TARGET_DIR=str(out / "cargo"), CARGO_PROFILE_RELEASE_DEBUG="0",
               CARGO_PROFILE_RELEASE_STRIP="symbols", CARGO_NET_OFFLINE="true",
               CARGO_ENCODED_RUSTFLAGS="\x1f".join((f"--remap-path-prefix={Path.home()}=/local",
                                                    f"--remap-path-prefix={ROOT}=/src")))
    for key in ("RUSTFLAGS", "CARGO_BUILD_TARGET", "RUSTC_WRAPPER"):
        env.pop(key, None)
    env["RUSTC_WRAPPER"] = str(HERE / "rustc-wrapper.sh")
    # 系统 go 可能早于 go.mod；直接运行已缓存的指定工具链，避免触发在线下载或校验。
    version = next(line.split()[1] for line in (ROOT / "desktop/app/go.mod").read_text().splitlines()
                   if line.startswith("go "))
    cache, arch = subprocess.check_output(["go", "env", "GOMODCACHE", "GOHOSTARCH"],
                                          text=True, env=env).splitlines()
    cached = Path(cache) / f"golang.org/toolchain@v0.0.1-go{version}.darwin-{arch}/bin/go"
    go = cached if cached.is_file() else "go"
    run(go, "version", env=env)
    for name, folder in BACKENDS.items():
        run("cargo", "build", "--offline", "--locked", "--release", "--manifest-path",
            ROOT / folder / "Cargo.toml", "--bin", name, env=env)
        shutil.copyfile(out / "cargo/release" / name, mac / name)
        (mac / name).chmod(0o755)
    run(go, "-C", ROOT / "desktop/app", "build", "-buildvcs=false", "-trimpath", "-mod=readonly",
        "-ldflags=-s -w", "-o", mac / "tickstage-desktop", ".", env=env)
    run("/usr/bin/clang", "-fobjc-arc", "-Wall", "-Werror", "-O2", "-framework", "AppKit",
        HERE / "launcher.m", "-o", mac / "Tickstage", env=env)


def audit(app, runtime, samples):
    contents = app / "Contents"
    allowed = {"Info.plist", "_CodeSignature/CodeResources"}
    allowed.update("MacOS/" + name for name in BINARIES)
    for directory, files in (("Runtime", runtime), ("Samples", samples)):
        for name, data in files.items():
            rel = f"Resources/{directory}/{name}"
            allowed.add(rel)
            if (contents / rel).read_bytes() != data:
                raise ValueError(f"资源不一致：{rel}")
    for p in app.rglob("*"):
        if p.is_symlink():
            raise ValueError(f"包内链接：{p}")
        if p.is_dir():
            continue
        allowed.remove(str(p.relative_to(contents)))
        data = p.read_bytes()
        if any(s in data for s in (b"/Users/", os.fsencode(ROOT), os.fsencode(Path.home()))):
            raise ValueError(f"包内存在个人路径：{p}")
    if allowed:
        raise ValueError(f"缺少文件：{allowed}")
    for name in BINARIES:
        binary = contents / "MacOS" / name
        libs = subprocess.check_output(["/usr/bin/otool", "-L", binary], text=True)
        for line in libs.splitlines()[1:]:
            if not line.strip().startswith(("/System/Library/", "/usr/lib/")):
                raise ValueError(f"{name} 引用了外部库：{line}")
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if info["TickstageRuntime"] != digest(runtime):
        raise ValueError("运行时摘要不匹配")
    signature = subprocess.check_output(["/usr/bin/codesign", "-dv", "--verbose=3", app],
                                        stderr=subprocess.STDOUT, text=True)
    if "Signature=adhoc" not in signature:
        raise ValueError("预期本机临时签名")
    run("/usr/bin/codesign", "--verify", "--deep", "--strict", "--verbose=2", app)


def build():
    if sys.platform != "darwin":
        sys.exit("只能在 macOS 上构建")
    runtime, samples = resources()
    out = fresh("macos-")
    print("构建目录", out, flush=True)
    app = out / "Tickstage.app"
    contents = app / "Contents"
    mac = contents / "MacOS"
    mac.mkdir(parents=True)
    compile_programs(out, mac)
    info = plistlib.loads(source("desktop/macos/Info.plist"))
    info["TickstageRuntime"] = digest(runtime)
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    for directory, files in (("Runtime", runtime), ("Samples", samples)):
        for name, data in files.items():
            dst = contents / "Resources" / directory / name
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(data)
    for name in BINARIES[1:]:
        run("/usr/bin/codesign", "--force", "--sign", "-", mac / name)
    run("/usr/bin/codesign", "--force", "--sign", "-", app)
    audit(app, runtime, samples)
    print(app)


if __name__ == "__main__":
    build()
