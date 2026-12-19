#!/usr/bin/env bash
set -euo pipefail
umask 077

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd -P)"
MC_VERSION=1.21.11
HOME_DIR="$REPO/out/acceptance/bench"
CACHE="$REPO/acceptance/.cache"
SERVER=paper-12111
CLIENT="${TICKSTAGE_BENCH_CLIENT:-fabric-tickstage-bench-12111}"
ACCOUNT="${TICKSTAGE_BENCH_ACCOUNT:-TsBench}"
SERVER_DIR="$HOME_DIR/run/$SERVER"
UA="tickstage-acceptance-bench/0.1"
export MCT_HOME="${TICKSTAGE_BENCH_MCT_HOME:-$CACHE/mct-home}"

log() { printf '[bench] %s\n' "$*" >&2; }
die() { printf '[bench] 错误：%s\n' "$*" >&2; exit 1; }
mctp() {
  local output rc=0
  output="$(mct --project "$HOME_DIR" "$@")" || rc=$?
  if [ "$rc" -eq 0 ] && ! printf '%s\n' "$output" | jq -es 'length == 1 and (.[0] | type == "object")' >/dev/null 2>&1; then
    printf '[bench] mct %s 返回无效 JSON，输出开头 %.160s\n' "$*" "$output" >&2
    return 1
  fi
  printf '%s\n' "$output"
  return "$rc"
}
case "$CLIENT" in .|..|-*) die "无效客户端名" ;; esac
case "$CLIENT$ACCOUNT" in *[!A-Za-z0-9._-]*) die "客户端名与账号只能用字母、数字、点、下划线、连字符" ;; esac
need() { command -v "$1" >/dev/null || die "缺少 $1"; }

client_game_dir() { echo "$MCT_HOME/clients/$CLIENT/minecraft"; }

seed_runtime() {
  local src="$HOME/.mct/cache/client/runtime/$MC_VERSION" dst="$MCT_HOME/cache/client/runtime/$MC_VERSION"
  [ -d "$dst" ] && return
  mkdir -p "$(dirname "$dst")"
  if [ -d "$src" ]; then
    log "从 $src 克隆客户端运行时缓存"
    cp -cR "$src" "$dst" 2>/dev/null || cp -R "$src" "$dst"
  fi
}

lock_bench() {
  mkdir -p "$HOME_DIR" "$MCT_HOME"
  MCT_HOME="$(cd "$MCT_HOME" && pwd -P)"
  [ ! "$MCT_HOME" -ef "$HOME/.mct" ] || die "请指定独立的 MCT_HOME"
  export MCT_CACHE_DIR="$MCT_HOME/cache"
  exec 8>>"$MCT_HOME/.tickstage.lock" 9>>"$HOME_DIR/.bench.lock"
  python3 - <<'PY'
import fcntl
try:
    for fd in (8, 9):
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    raise SystemExit("[bench] 测试台有操作正在执行，请稍后重试")
PY
  local version
  version="$(mct --cli-version)" || die "无法获取 mct 版本"
  [ "$version" = 0.20.2 ] || die "进程核验仅适配 mct 0.20.2，当前为 $version"
}

guard() {
  python3 - "$HOME_DIR" "$SERVER" "$CLIENT" "$@" <<'PY'
import ctypes, errno, json, locale, os, re, struct, subprocess, sys, time
from datetime import datetime
from pathlib import Path

root, server, client, action, *args = sys.argv[1:]
home = Path(root)
mct = Path(os.environ["MCT_HOME"])
paper = home / "run" / server
instance = mct / "clients" / client
game = instance / "minecraft"
state = home / "state.env"
server_file = paper / ".mct-runtime.json"
clients_file = mct / "state/clients.json"
project = home / "mct.json"
roles = ("server", "launcher", "client")
probe_locale = "en_US.UTF-8"

def require(ok, why, kind="无法核验"):
    if not ok:
        sys.exit(f"[bench] {kind}：{why}，保留记录")

def match(ok, why):
    require(ok, why, "身份不符")

def read(path):
    try:
        return path.read_bytes()
    except FileNotFoundError:
        return None

def run(*cmd):
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            env=dict(os.environ, LC_ALL=probe_locale), encoding="utf-8")
    stdout, stderr = proc.communicate()
    if cmd[0] == "lsof":
        stderr = re.sub(r'(?m)^[ \t]+assuming "dev=[0-9a-f]+" from mount table(?:\n|$)', "", stderr)
        stderr = re.sub(r"(?m)^lsof: +WARNING: can't stat\(\) smbfs(?: file system)?(?: /[^\n]*)?\n"
                        r"(?:[ \t]+Output information may be incomplete\.\n)?", "", stderr)
    require(proc.returncode == 0 and not stderr and stdout.strip(),
            f"{cmd[0]} 查询失败 (rc={proc.returncode}) {stderr.strip()}")
    return stdout.rstrip("\n")

def sockets():
    found = {}
    pid = None
    for line in run("lsof", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn").splitlines():
        if line.startswith("p"):
            pid = int(line[1:])
        elif line.startswith("n"):
            addr, port = line[1:].rsplit(":", 1)
            require(pid is not None and addr, "lsof 返回了不完整的监听信息")
            found.setdefault(int(port), set()).add((pid, addr))
    require(found, "lsof 未返回有效的监听信息")
    return found

def table():
    rows = {}
    for line in run("ps", "-A", "-o", "pid=,ppid=,pgid=").splitlines():
        pid, parent, group = map(int, line.split())
        rows[pid] = (parent, group)
    require(os.getpid() in rows and 1 in rows, "ps 进程表不完整")
    return rows

bsd = struct.Struct("=12I48s6IQQ")
lib = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)

def birth(pid):
    buf = ctypes.create_string_buffer(bsd.size)
    ctypes.set_errno(0)
    n = lib.proc_pidinfo(pid, 3, 0, buf, bsd.size)
    if n == 0 and ctypes.get_errno() == errno.ESRCH:
        return None
    require(n == bsd.size, f"PID {pid} 无法读取启动时间")
    sec, usec = bsd.unpack(buf)[-2:]
    require(sec > 0 and usec < 1000000, f"PID {pid} 启动时间无效")
    return sec * 1000000 + usec

def identity(role, pid, rows):
    start = birth(pid)
    if pid not in rows:
        require(start is None, f"{role} PID {pid} 未出现在 ps 进程表")
        return None
    require(start, f"{role} PID {pid} 在查询中退出")
    buf = ctypes.create_string_buffer(4096)
    require(lib.proc_pidpath(pid, buf, len(buf)) > 0, f"{role} PID {pid} 可执行文件缺失")
    exe = os.fsdecode(buf.value)
    cmd = run("ps", "-ww", "-p", str(pid), "-o", "command=").strip()
    cwd = [s[1:] for s in run("lsof", "-a", "-p", str(pid), "-d", "cwd", "-Fn").splitlines() if s.startswith("n")]
    require(len(cwd) == 1 and cwd[0] and Path(exe).is_absolute(), f"{role} PID {pid} 路径缺失")
    match(Path(exe).name == ("node" if role == "launcher" else "java"), f"{role} PID {pid} 可执行文件")
    match(cwd[0] == str(paper if role == "server" else game), f"{role} PID {pid} 工作目录")
    if role == "server":
        match(f" -jar {paper}/{s['server_jar']} " in f" {cmd} ", f"server PID {pid} 启动参数")
    elif role == "launcher":
        match("/launch-fabric-client.mjs " in cmd and f" --game-dir {game} " in cmd + " ", f"launcher PID {pid} 启动参数")
    else:
        match(f" --gameDir {game} " in cmd + " ", f"client PID {pid} 启动参数")
    match(birth(pid) == start, f"{role} PID {pid} 查询时身份变化")
    return dict(pid=str(pid), start=str(start), exe=exe, cwd=cwd[0], cmdline=cmd)

def valid_pid(pid):
    require(type(pid) is int and 1 < pid <= 2147483647, f"非法 PID {pid!r}，需要大于 1 的整数")
    return pid

def port(value):
    require(re.fullmatch("[1-9][0-9]{0,4}", value) and int(value) <= 65535, f"端口无效 {value!r}")
    return int(value)

def save():
    tmp = state.with_suffix(".tmp")
    tmp.write_text("".join(f"{k}={v}\n" for k, v in s.items()))
    tmp.replace(state)

def remember(role, info):
    (home / (role + ".cmdline")).write_text(info["cmdline"] + "\n")
    for key in ("pid", "start", "exe", "cwd"):
        s[role + "_" + key] = info[key]
    print(f"[bench] 记录 {role} PID {info['pid']}，启动时间 {info['start']} µs", file=sys.stderr)

def saved(role):
    info = {k: s[role + "_" + k] for k in ("pid", "start", "exe", "cwd")}
    info["cmdline"] = (home / (role + ".cmdline")).read_text().rstrip("\n")
    require(all(info.values()), f"{role} 身份字段缺失")
    require(info["pid"].isascii() and info["pid"].isdecimal(), f"{role} PID 格式无效")
    valid_pid(int(info["pid"]))
    return info

def runtime():
    raw = {path: read(path) for path in (server_file, clients_file, project)}
    entries = {}
    if raw[server_file] is not None:
        entries["server"] = json.loads(raw[server_file])
    if raw[clients_file] is not None:
        clients = json.loads(raw[clients_file])["clients"]
        require(isinstance(clients, dict) and set(clients) <= {client}, "MCT_HOME 里有其他客户端记录")
        if client in clients:
            entries["launcher"] = clients[client]
    for entry in entries.values():
        valid_pid(entry["pid"])
    return raw, entries

def check_runtime(raw, entries):
    profile = json.loads(raw[project])
    match(profile["defaultProfile"] == "bench" and
          profile["profiles"]["bench"] == {"servers": [server], "clients": [client]}, "mct 工程配置")
    match(s["mct_home"] == str(mct) and s["client_name"] == client, "MCT_HOME 或客户端名")
    require(s["server_jar"] and s["pending"] in ("", *roles) and
            s.get("failed", "") in ("", *roles), "缺少 Paper jar 名称或启动阶段无效")
    if not s["ws_port"]:
        require(not any(k in s for k in ("client_pid", "launcher_pid")) and s["pending"] in ("", "server"),
                "客户端缺少端口记录")
    if s["pending"]:
        require(s["pending"] + "_pid" not in s, "不能覆盖已有身份记录")
    if s.get("failed"):
        require(not s["pending"] and action in ("status", "down"), "启动未完成，请先 down")
    for role, entry in entries.items():
        if role == "server":
            match(entry["jar"] == s["server_jar"] and entry["port"] == port(s["port"]) and
                  entry["stdinPipe"] == str(paper / ".mct-stdin"), "服务器运行记录")
        else:
            match(entry["name"] == client and entry["wsPort"] == port(s["ws_port"]) and
                  entry["instanceDir"] == str(instance), "客户端运行记录")
        require(entry["startedAt"], f"{role} 缺少 mct 启动时间")
        if s.get("pending") != role:
            match(str(entry["pid"]) == s[role + "_pid"] and
                  entry["startedAt"] == s[role + "_started"], f"{role} 的 mct PID 或启动时间与测试台不一致")

def verify_rejection(role, code):
    errors = {
        "server": {"SERVER_NOT_FOUND", "SERVER_JAR_NOT_FOUND", "SERVER_ALREADY_RUNNING",
                   "PORT_IN_USE", "EULA_NOT_ACCEPTED", "ONLINE_MODE_ENABLED", "INVALID_PARAMS",
                   "NO_PROJECT", "NO_PROFILE"},
        "launcher": {"CLIENT_ALREADY_RUNNING", "PORT_CONFLICT", "INVALID_PARAMS", "INSTANCE_NOT_FOUND"},
    }
    if code not in errors[role]:
        return False

    known = None
    if role == "launcher":
        info = saved("server")
        pid = int(info["pid"])
        if identity("server", pid, table()) == info:
            known = pid
    def escaped(output):
        return not (str(paper).isascii() and str(game).isascii()) and ("M-" in output or r"\x" in output)

    markers = (f" -jar {paper}/", f"--game-dir {game} ", f"--gameDir {game} ")
    seen = set()
    commands = run("ps", "-Aww", "-o", "pid=,command=")
    if escaped(commands):
        return False
    for line in commands.splitlines():
        number, _, cmd = line.lstrip().partition(" ")
        pid = int(number)
        seen.add(pid)
        if pid != known and any(marker in cmd + " " for marker in markers):
            return False
    require(os.getpid() in seen and 1 in seen, "ps 进程表不完整")
    pid = None
    seen.clear()
    directories = run("lsof", "-nP", "-d", "cwd", "-Fpn")
    if escaped(directories):
        return False
    for line in directories.splitlines():
        if line.startswith("p"):
            pid = int(line[1:])
        elif line.startswith("n"):
            require(pid is not None, "lsof 工作目录缺少 PID")
            seen.add(pid)
            if pid != known and line[1:] in (str(paper), str(game)):
                return False
    require(os.getpid() in seen, "lsof 工作目录列表不完整")
    return True

def note_orphan(launcher, rows):
    if any(group == launcher for _, group in rows.values()):
        s["orphan_launcher"] = str(launcher)
        print(f"[bench] 启动器 {launcher} 已退出，可能有孤儿客户端，请人工确认", file=sys.stderr)

def capture(role, entries):
    require(role in entries, f"{role} 启动未完成，缺少 mct 运行记录，请人工确认")
    entry = entries[role]
    pid = entry["pid"]
    if action == "capture":
        output = "server-start.json" if role == "server" else "client-launch.json"
        response = json.loads((home / output).read_bytes())
        match(valid_pid(response["data"]["pid"]) == pid, f"{role} 启动返回 PID")
    rows = table()
    info = identity(role, pid, rows)
    if info is None:
        if role == "launcher":
            note_orphan(pid, rows)
        else:
            require(not any(g == pid for _, g in rows.values()), f"{role} PID {pid} 已退出，但进程组仍有成员")
        s[role + "_pid"] = str(pid)
        s[role + "_started"] = entry["startedAt"]
        s.update(pending="", failed=role)
        save()
        print(f"[bench] {role} PID {pid} 已退出", file=sys.stderr)
        if action == "capture":
            sys.exit(1)
        return
    start = int(info["start"])
    stamp = datetime.fromisoformat(entry["startedAt"].replace("Z", "+00:00")).timestamp()
    match(0 <= start - int(s["since"]) < 30_000_000 and -1000 <= stamp * 1_000_000 - start < 2_000_000,
          f"{role} 启动时间不在本轮窗口")
    remember(role, info)
    s[role + "_started"] = entry["startedAt"]
    s["pending"] = "client" if role == "launcher" else ""
    save()

def capture_child():
    launcher = valid_pid(int(s["launcher_pid"]))
    original = saved("launcher")
    for attempt in range(120):
        rows = table()
        current = identity("launcher", launcher, rows)
        if current is None:
            note_orphan(launcher, rows)
            s.update(pending="", failed="client")
            save()
            print(f"[bench] launcher PID {launcher} 已退出，未记录到客户端", file=sys.stderr)
            if action == "capture":
                sys.exit(1)
            return
        match(current == original, "客户端启动器")
        children = [p for p, (parent, group) in rows.items() if parent == launcher and group == launcher]
        if children:
            require(len(children) == 1, "启动器子进程不唯一")
            pid = valid_pid(children[0])
            info = identity("client", pid, rows)
            require(info, f"client PID {pid} 已退出")
            remember("client", info)
            s["pending"] = ""
            save()
            return
        if action == "down" and attempt >= 3:
            return
        time.sleep(.4)
    sys.exit("[bench] 启动器未拉起客户端")

def inspect(snapshot, ports, after=False):
    rows = table()
    live = {}
    for role, info in snapshot.items():
        pid = int(info["pid"])
        actual = identity(role, pid, rows)
        if actual:
            match(not info.get("exited"), f"{role} 已退出的 PID {pid} 被复用")
            for field in info:
                match(actual[field] == info[field], f"{role} PID {pid} 的 {field} 已改变")
            live[role] = pid
        if action != "starting":
            print(f"[bench] {role} PID {pid} " + ("确认归属" if actual else "已退出"), file=sys.stderr)
    if action == "starting":
        return live
    for role in ("server", "launcher"):
        if role not in snapshot:
            continue
        leader = int(snapshot[role]["pid"])
        group = {p for p, (_, g) in rows.items() if g == leader}
        expected = {leader} if role in live else set()
        if role == "launcher" and role not in live:
            if group:
                note_orphan(leader, rows)
                if not after and action == "down":
                    save()
                if "client" not in snapshot:
                    continue
            elif not after:
                s.pop("orphan_launcher", None)
        if role == "launcher" and "client" in live:
            expected.add(live["client"])
            match(rows[live["client"]][0] == live.get(role, 1), "客户端父进程")
        match(group == expected, f"{role} 进程组成员与记录不同，实际 {group}，预期 {expected}")
    listeners = sockets()
    for role, number in ports.items():
        bound = listeners.get(number, set())
        if role == "client" and "launcher" not in live and s.get("orphan_launcher"):
            continue
        if after:
            require(not bound, f"端口 {number} 仍有监听 {bound}")
        elif bound:
            allowed = ("127.0.0.1",) if role == "server" else ("127.0.0.1", "[::1]")
            match(all(pid == live.get(role) and addr in allowed for pid, addr in bound),
                  f"{role} 端口 {number} 监听者或地址不符 {bound}")
        elif action in ("ready", "scenario") or (role == "server" and action in ("probe", "stop-client", "begin-client")):
            require(False, f"{role} 端口 {number} 未监听")
    return live

def retire_exited(raw, entries, live):
    require(all(read(p) == data for p, data in raw.items()), "核验期间 mct 记录发生变化")
    if "launcher" in entries and "launcher" not in live:
        lock = clients_file.parent / "clients.lock"
        owner = lock / "owner.json"
        try:
            lock.mkdir()
        except FileExistsError:
            sys.exit("[bench] mct 的 clients.lock 已被占用，保留记录，稍后重试 down")
        try:
            owner.write_text(json.dumps({"pid": os.getpid(), "acquiredAtMs": time.time_ns() // 1_000_000}))
            require(read(clients_file) == raw[clients_file], "加锁期间 mct 客户端记录发生变化")
            data = json.loads(raw[clients_file])
            del data["clients"][client]
            if data.get("defaultClient") == client:
                del data["defaultClient"]
            raw[clients_file] = (json.dumps(data, indent=2) + "\n").encode()
            tmp = clients_file.with_suffix(".bench.tmp")
            tmp.write_bytes(raw[clients_file])
            tmp.replace(clients_file)
        finally:
            owner.unlink(missing_ok=True)
            lock.rmdir()
    if "server" in entries and "server" not in live:
        require(read(server_file) == raw[server_file], "mct 服务器记录发生变化")
        server_file.unlink()
        raw[server_file] = None

def stop(raw, snapshot, ports, gap):
    client_only = action == "stop-client"
    command = ["client", "stop", client] if client_only else ["down"]
    log = home / ("client-stop.json" if client_only else "down.json")
    require(all(read(p) == data for p, data in raw.items()), "核验期间 mct 记录发生变化")
    with log.open("w") as out:
        rc = subprocess.Popen(["mct", "--project", root, *command], stdout=out, pass_fds=(8, 9)).wait()
    require(rc == 0, f"mct {' '.join(command)} 失败 (rc={rc})，见 {log}，残留请人工处理")
    output = log.read_bytes()
    try:
        result = json.loads(output)
    except ValueError:
        sys.exit(f"[bench] mct {' '.join(command)} 返回无效 JSON，输出开头 {output[:160]!r}，保留记录")
    require(result["success"] is True and (client_only or result["data"]["allClean"] is True),
            f"mct 未确认停止，见 {log}，残留请人工处理")
    targets = [r for r in snapshot if not client_only or r != "server"]
    remaining = inspect({r: snapshot[r] for r in targets},
                        {r: p for r, p in ports.items() if not client_only or r != "server"}, True)
    require(not remaining, f"mct 返回后仍有进程 {remaining}，请人工处理")
    require(not s.get("orphan_launcher"), "可能有孤儿客户端，请人工确认")
    require(not gap, "启动失败且没有运行记录，可能有孤儿进程，请人工确认")
    if client_only:
        for key in list(s):
            if key.startswith(("launcher_", "client_")) and key != "client_name":
                del s[key]
        s["ws_port"] = ""
        save()
    else:
        state.unlink()
    for role in targets:
        (home / (role + ".cmdline")).unlink(missing_ok=True)
    print("[bench] 已停止，目标进程均已退出，端口无监听", file=sys.stderr)

def main():
    if action == "pick":
        first, used = port(args[0]), sockets()
        for p in range(first, min(first + 51, 65536)):
            if p not in used:
                print(p)
                return
        sys.exit("[bench] 找不到空闲端口")

    raw, entries = runtime()
    if action in ("idle", "begin-server"):
        require(not state.exists() and not entries, "有未清理的记录，请先 down")
        if action == "begin-server":
            s.update(port=args[0], ws_port="", server_jar=args[1], mct_home=str(mct),
                     client_name=client, pending="server", since=str(time.time_ns() // 1000))
            save()
        return
    if not state.exists():
        require(not entries, "缺少测试台身份记录")
        require(action in ("status", "down"), "测试台未启动")
        print("[bench] 测试台未启动", file=sys.stderr)
        return
    for line in state.read_text().splitlines():
        key, value = line.split("=", 1)
        require(key and key not in s, "身份记录键重复或为空")
        s[key] = value
    check_runtime(raw, entries)
    pending = s["pending"]
    if action == "rejected":
        require(pending == args[0] and pending in ("server", "launcher"), "启动阶段已改变")
        if pending not in entries and verify_rejection(pending, args[1]):
            s["pending"] = ""
            if pending == "server":
                s["failed"] = "server"
            else:
                s["ws_port"] = ""
            save()
        return
    gap = pending in ("server", "launcher") and pending not in entries
    if gap:
        print(f"[bench] {pending} 无运行记录，可能有孤儿进程，请人工确认", file=sys.stderr)
        require(action == "down" and entries, "无法补录身份，人工恢复步骤见脚本头部")
    if s["pending"]:
        require(action in ("capture", "down"), "上次启动未完成，请先 down")
        if not gap and pending in ("server", "launcher"):
            capture(s["pending"], entries)
        if s["pending"] == "client":
            capture_child()
    if action == "capture":
        return
    ports = {"server": port(s["port"])}
    if s["ws_port"] and not gap:
        ports["client"] = port(s["ws_port"])
    incomplete = s["pending"] or s.get("failed")
    active = roles if s["ws_port"] else ("server",)
    if incomplete:
        active = roles[:roles.index(incomplete)]
    snapshot = {r: saved(r) for r in active}
    if incomplete and incomplete + "_pid" in s:
        pid = valid_pid(int(s[incomplete + "_pid"]))
        snapshot[incomplete] = {"pid": str(pid), "exited": True}
    require(set(entries) <= set(snapshot), "存在未核验的 mct 目标")
    require(all(r in snapshot or r + "_pid" not in s for r in roles), "存在未核验的测试台 PID")
    live = inspect(snapshot, ports)
    for role in ("server", "launcher"):
        require(role not in live or role in entries, f"{role} 存活但 mct 记录缺失")
    if action in ("down", "stop-client"):
        retire_exited(raw, entries, live)
        require(not s.get("orphan_launcher") or "server" in live, "可能有孤儿客户端，请人工确认")
        if action == "down" or "client" in ports:
            stop(raw, snapshot, ports, gap)
    elif action == "starting":
        require("server" in live, "Paper 在就绪前退出，请查看 .mct-console.log")
    elif action == "status":
        require(not s.get("orphan_launcher"), "可能有孤儿客户端，请人工确认")
        print(f"bench: {root}\nport: {s['port']}  ws_port: {s['ws_port'] or '-'}")
        print(f"server_pid: {live.get('server', '-')}  client: {client} pid: {live.get('client', '-')} "
              f"launcher: {live.get('launcher', '-')}")
    elif action == "begin-client":
        require("client" not in ports and "launcher" not in entries, "客户端尚未停止")
        s.update(ws_port=args[0], pending="launcher", since=str(time.time_ns() // 1000))
        save()
        print(s["port"])
    elif action in ("scenario", "ready"):
        require(set(live) == set(active) and (action != "scenario" or "client" in live),
                "请先 up 并确认所需进程均在运行")

s = {}
try:
    locale.setlocale(locale.LC_ALL, probe_locale)
    main()
except locale.Error:
    sys.exit(f"[bench] 无法核验：{probe_locale} 不可用，保留记录")
except (OSError, ValueError, KeyError, TypeError, AttributeError) as e:
    sys.exit(f"[bench] 无法核验：{e}，保留记录")
PY
}

paper_verify() {
  local sha
  [ -f "$1" ] && [ -f "$1.meta.json" ] || return 1
  sha="$(jq -er '.downloads."server:default".checksums.sha256' "$1.meta.json")" || return 1
  [[ "$sha" =~ ^[0-9a-f]{64}$ ]] && [ "$(shasum -a 256 "$1" | cut -d' ' -f1)" = "$sha" ]
}

fetch_paper() {
  local meta url sha name jar build="${TICKSTAGE_PAPER_BUILD:-latest}" cand
  mkdir -p "$CACHE/paper"
  meta="$(curl -fsSL --retry 3 --http1.1 -A "$UA" "https://fill.papermc.io/v3/projects/paper/versions/$MC_VERSION/builds/$build" 2>/dev/null)" || meta=""
  if [ -z "$meta" ]; then
    jar=""
    for cand in "$CACHE"/paper/paper-"$MC_VERSION"-*.jar; do
      [ -f "$cand" ] || continue
      [ "$build" = latest ] || [ "$(jq -r .id "$cand.meta.json" 2>/dev/null)" = "$build" ] || continue
      if paper_verify "$cand"; then
        if [ -z "$jar" ] || [ "$cand" -nt "$jar" ]; then jar="$cand"; fi
      else
        log "缓存 $cand 没有元数据或 sha256 不符，不使用"
      fi
    done
    [ -n "$jar" ] || die "无法查询 Paper 构建 ${build}，且缓存里没有能校验通过的 jar"
    log "离线：使用缓存 $(basename "$jar")（构建 $(jq -r .id "$jar.meta.json")，sha256 已重新校验）"
    echo "$jar"; return
  fi
  name="$(echo "$meta" | jq -r '.downloads."server:default".name')"
  url="$(echo "$meta" | jq -r '.downloads."server:default".url')"
  sha="$(echo "$meta" | jq -r '.downloads."server:default".checksums.sha256')"
  [[ "$name" =~ ^paper-[0-9.]+-[0-9]+\.jar$ && "$url" = https://* && "$sha" =~ ^[0-9a-f]{64}$ ]] \
    || die "Paper API 返回的元数据不完整"
  jar="$CACHE/paper/$name"
  echo "$meta" > "$jar.meta.json"
  if ! paper_verify "$jar"; then
    log "下载 $name"
    curl -fsSL --retry 3 --http1.1 -A "$UA" -o "$jar.part" "$url" || die "下载 $name 失败"
    [ "$(shasum -a 256 "$jar.part" | cut -d' ' -f1)" = "$sha" ] || { rm -f "$jar.part"; die "$name 的 sha256 与 Paper API 不一致"; }
    mv "$jar.part" "$jar" || die "保存 $name 失败"
  fi
  log "Paper：${name}（构建 $(echo "$meta" | jq -r .id)，sha256 ${sha}）"
  echo "$jar"
}

build_plugins() {
  local out="$HOME_DIR/build"
  rm -rf "$out"
  log "从当前源码构建 StudioFxPlayer 与 StudioCombat → $out"
  "$REPO/local/build.sh" --out "$out" --parts fx-player,paper >"$HOME_DIR/build.log" 2>&1 || {
    tail -30 "$HOME_DIR/build.log" >&2
    if grep -q 'agent/node_modules' "$HOME_DIR/build.log"; then log "请检查依赖，在 agent 下运行 npm ci"; fi
    die "插件构建失败，见 $HOME_DIR/build.log"
  }
}

prepare_server() {
  local jar="$1" port="$2" plugins="$SERVER_DIR/plugins" p
  shift 2
  mkdir -p "$SERVER_DIR"
  rm -f "$SERVER_DIR"/paper-*.jar
  cp "$jar" "$SERVER_DIR/"
  [ -f "$HOME_DIR/build/jars/studio-fx-player-0.1.0.jar" ] || die "没有插件产物，先不带 --no-build 运行 up"
  rm -rf "$plugins"
  mkdir -p "$plugins"
  cp "$HOME_DIR/build/jars/studio-fx-player-0.1.0.jar" "$HOME_DIR/build/jars/studio-combat-paper-0.1.0.jar" "$plugins/"
  for p in "$@"; do
    if [ -d "$p" ]; then cp -R "$p"/. "$plugins/"; else cp "$p" "$plugins/"; fi
  done
  (cd "$plugins" && find . -maxdepth 1 -name '*.jar' | sort) > "$HOME_DIR/plugins.txt"
  log "插件：$(tr '\n' ' ' < "$HOME_DIR/plugins.txt")"
  local props="$SERVER_DIR/server.properties" kv k
  local flat='{"biome":"minecraft:plains","layers":[{"block":"minecraft:bedrock","height":1},{"block":"minecraft:dirt","height":2},{"block":"minecraft:grass_block","height":1}]}'
  touch "$props"
  for kv in "server-ip=127.0.0.1" "server-port=$port" "online-mode=false" "enable-rcon=false" "enable-query=false" \
            "level-type=minecraft\\:flat" "generator-settings=$flat" "generate-structures=false" "spawn-protection=0" "difficulty=peaceful" \
            "spawn-monsters=false" "view-distance=6" "simulation-distance=6" "motd=tickstage-bench" "enforce-secure-profile=false"; do
    k="${kv%%=*}"
    grep -v "^$k=" "$props" > "$props.tmp" || true
    echo "$kv" >> "$props.tmp"
    mv "$props.tmp" "$props"
  done
  cat > "$HOME_DIR/mct.json" <<EOF
{
  "project": "tickstage-bench",
  "defaultProfile": "bench",
  "profiles": { "bench": { "servers": ["$SERVER"], "clients": ["$CLIENT"] } },
  "servers": { "$SERVER": { "jar": "$(basename "$jar")", "jvmArgs": ["-Xms1G", "-Xmx2G"] } },
  "timeout": { "serverReady": 180, "clientReady": 180, "default": 15 }
}
EOF
}

ensure_client() {
  if [ -f "$MCT_HOME/clients/$CLIENT/instance.json" ]; then
    log "复用客户端实例 $CLIENT"
  else
    seed_runtime
    log "创建客户端实例 ${CLIENT}（Fabric ${MC_VERSION}，账号 ${ACCOUNT}）"
    mctp client create "$CLIENT" --version "$MC_VERSION" --loader fabric --account "$ACCOUNT" --mute --width 1280 --height 720 >"$HOME_DIR/client-create.json"
  fi
}

launch_mct() {
  local role="$1" file="$HOME_DIR/$2" rc=0 code
  shift 2
  mctp "$@" >"$file" 2>"$file.stderr" || rc=$?
  cat "$file.stderr" >&2
  if [ "$rc" -lt 128 ] && code="$(jq -ers 'select(length == 1 and .[0].success == false) | .[0].error.code // "UNKNOWN"' "$file" "$file.stderr" 2>/dev/null)"; then
    guard rejected "$role" "$code"
    die "mct $1 $2 启动失败（见 ${file}）"
  fi
  [ "$rc" -eq 0 ] || die "mct $1 $2 启动失败（rc=${rc}，见 ${file}）"
  guard capture
}

start_server() {
  local port="$1" jar="$2" console="$SERVER_DIR/.mct-console.log" i
  log "启动 Paper（127.0.0.1:${port}，离线模式）"
  guard begin-server "$port" "$(basename "$jar")"
  launch_mct server server-start.json server start "$SERVER" --eula --no-wait
  for ((i=0; i<180; i++)); do
    if grep -qF 'Done (' "$console"; then
      guard ready
      return
    fi
    if (( i % 3 == 2 )); then guard starting; fi
    sleep 1
  done
  die "服务器 180 秒内未就绪（见 ${console}）"
}

launch_client() {
  local extra="${1:-}" port ws options="${JAVA_TOOL_OPTIONS:-}"
  if [ -n "$extra" ]; then
    case "$extra" in *\"*|*\'*|*:*) die "额外 Mod 目录不能包含引号或冒号" ;; esac
    log "本次启动加载额外 Mod 目录 $extra"
    options="-Dfabric.addMods=\"$extra\""
  fi
  ws="$(guard pick "${TICKSTAGE_BENCH_WS_PORT:-25700}")"
  port="$(guard begin-client "$ws")"
  JAVA_TOOL_OPTIONS="$options" launch_mct launcher client-launch.json client launch "$CLIENT" \
    --account "$ACCOUNT" --server "127.0.0.1:$port" --ws-port "$ws"
  mctp client wait-ready "$CLIENT" --timeout 240 >"$HOME_DIR/client-ready.json" || { cat "$HOME_DIR/client-ready.json" >&2; die "客户端未能进服"; }
  guard ready
  log "客户端 $CLIENT 已进服"
  mctp server exec "op $ACCOUNT" >/dev/null
}

cleanup_on_error() {
  local rc=$?
  trap - EXIT INT TERM HUP
  if [ "$rc" -ne 0 ]; then
    log "启动中断（rc=${rc}），按记录核验后清理"
    guard down || log "自动清理未完成，请检查 $HOME_DIR"
  fi
  exit "$rc"
}

protect_launch() {
  trap 'exit 130' INT
  trap 'exit 143' TERM
  trap 'exit 129' HUP
  trap cleanup_on_error EXIT
}

cmd_up() {
  local build=1 client=1 extra="" jar port plugins=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --no-build) build=0; shift ;;
      --no-client) client=0; shift ;;
      --plugin) [ -e "${2:?--plugin 需要 jar 或目录}" ] || die "--plugin $2 不存在"; plugins+=("$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"); shift 2 ;;
      --extra-mods) extra="$(cd "${2:?--extra-mods 需要目录}" && pwd -P)"; shift 2 ;;
      *) die "未知参数 $1" ;;
    esac
  done
  need java; need curl; need shasum
  guard idle
  [ "$build" = 0 ] || [ -d "$REPO/agent/node_modules" ] || die "缺少 agent/node_modules，请先在 agent 下运行 npm ci"
  jar="$(fetch_paper)"
  [ "$build" = 1 ] && build_plugins
  port="$(guard pick "${TICKSTAGE_BENCH_PORT:-25591}")"
  prepare_server "$jar" "$port" ${plugins[@]+"${plugins[@]}"}
  protect_launch
  start_server "$port" "$jar"
  if [ "$client" = 1 ]; then
    ensure_client
    launch_client "$extra"
  fi
  guard status
  trap - EXIT INT TERM HUP
}

server_say() {
  local out
  out="$(mctp server exec "$1")" || { printf '%s\n' "$out" >&2; return 1; }
  echo "$out" | jq -e '.success == true' >/dev/null || { printf '%s\n' "$out" >&2; return 1; }
  echo "$out"
}
say_or_die() { server_say "$1" > "$2" || die "服务器命令「$1」失败（见 $2）"; }
lines() { jq -r '.data.output[]?' "$1" | sed 's/^\[[0-9:]*\] \[[^]]*\]: //'; }

bench_state() {
  say_or_die "studiocombat list" "$HOME_DIR/list.json"
  lines "$HOME_DIR/list.json" | awk '$1 == "bench" { n++; state=$2 } END { if (n != 1) exit 1; print state }' \
    || die "局列表缺少唯一的 bench 会话"
}

field() { lines "$1" | sed -n "s/^$2: //p"; }

check_outcome() {
  local f="$1" tick digest outcome
  [ "$(field "$f" session)" = bench ] && [ "$(field "$f" result)" = finished ] || die "bench 未正常结束"
  case "$(field "$f" state)" in finished|closed) ;; *) die "会话状态与结算不符" ;; esac
  tick="$(field "$f" tick)"
  digest="$(field "$f" digest)"
  outcome="$(field "$f" outcome)"
  [[ "$tick" =~ ^[1-9][0-9]*$ && "$digest" =~ ^[0-9a-f]{16}$ ]] || die "结算 tick 或 digest 无效"
  printf '%s\n' "$outcome" | jq -es --arg digest "$digest" --argjson tick "$tick" '
    length == 1 and (.[0] | .digest == $digest and .durationTicks == $tick and has("winner") and
      (if .reason == "victory" then (.winner | type == "string" and length > 0)
       else (.reason == "wipe" or .reason == "timeout") and .winner == null end))' >/dev/null \
    || die "outcome 缺失或与局状态不一致（见 ${f}）"
  [ -z "$2" ] || [ "$2" = "$digest" ] || die "digest 期望 $2，实际 $digest"
  [ -z "$3" ] || [ "$3" = "$tick" ] || die "tick 期望 $3，实际 $tick"
}

check_residue() {
  local f="$1" key sessions
  for key in owned orphansBySession; do
    [ "$(field "$f" "$key")" = "{}" ] || die "回收后 $key 缺失或非空"
  done
  for key in orphans liveDisplays liveInteractions activeBossBars fxActive activeTasks chunkTicketsHeld; do
    [ "$(field "$f" "$key")" = 0 ] || die "回收后 $key 缺失或非零"
  done
  [ "$(field "$f" taskCancelled)" = true ] || die "未确认任务已取消"
  sessions="$(field "$f" sessions)"
  printf '%s\n' "$sessions" | jq -es '
    length == 1 and (.[0] | type == "object" and has("bench") and
      all(.[]; .state == "closed" and .taskCancelled == true and .liveEntities == 0 and
        .liveDisplays == 0 and .liveInteractions == 0 and .activeBossBars == 0 and
        .residualAfterCleanup == 0 and .fxActive == 0 and .platesHiddenFromSelf == 0 and .lostVisuals == 0))' >/dev/null \
    || die "缺少 bench 会话、回收字段不完整或有残留：$sessions"
}

cmd_scenario() {
  local scenario="" seed=7 digest="" tick="" shots="$HOME_DIR/screens" ts out end i=0 st=""
  if [[ $# -gt 0 && "$1" != --* ]]; then scenario="$1"; shift; fi
  if [[ $# -gt 0 && "$1" != --* ]]; then seed="$1"; shift; fi
  [[ "$scenario" =~ ^[A-Za-z0-9_-]*$ && "$seed" =~ ^-?[0-9]+$ ]] || die "场景名或种子无效"
  while [ $# -gt 0 ]; do
    case "$1" in
      --expect-digest)
        digest="$(printf '%s' "${2:?需要十六进制摘要}" | tr A-F a-f)"
        [[ "$digest" =~ ^[0-9a-f]{16}$ ]] || die "摘要必须是 16 位十六进制数" ;;
      --expect-tick)
        [[ "${2:?需要 tick}" =~ ^[0-9]+$ ]] || die "tick 不是非负整数"
        tick="$(printf '%s' "$2" | sed 's/^0*//')"
        tick="${tick:-0}" ;;
      *) die "未知参数 $1" ;;
    esac
    shift 2
  done
  guard scenario
  mkdir -p "$shots"
  ts="$(date +%Y%m%d-%H%M%S)"
  mctp chat clear >/dev/null || true
  mctp chat command "studiocombat help" --via client >"$HOME_DIR/help.json" || die "客户端执行 /studiocombat help 失败"
  mctp chat wait --match "StudioCombat" --timeout 10 >/dev/null || die "玩家没有收到 /studiocombat help 的回复"
  mctp chat history --last 12 > "$HOME_DIR/help-chat.json"
  jq -r '.data.data.messages[]?.plain' "$HOME_DIR/help-chat.json" | grep -E "StudioCombat|/scb" | head -3 >&2 || true
  say_or_die "studiocombat scenarios" "$HOME_DIR/scenarios.json"
  lines "$HOME_DIR/scenarios.json" >&2
  if [ -z "$scenario" ]; then
    scenario="$(lines "$HOME_DIR/scenarios.json" | sed -n 's/^\([a-z0-9_-]*\) .* ok (.*/\1/p' | head -1)"
    [ -n "$scenario" ] || die "没有可用的内置场景（见 $HOME_DIR/scenarios.json）"
  fi
  log "开局：场景 ${scenario}，种子 $seed"
  say_or_die "time set day" /dev/null
  say_or_die "weather clear" /dev/null
  say_or_die "gamerule minecraft:advance_time false" /dev/null
  say_or_die "gamemode spectator $ACCOUNT" /dev/null
  server_say "studiocombat stop bench force" >/dev/null 2>&1 || true
  server_say "studiocombat forget bench" >/dev/null 2>&1 || true
  say_or_die "studiocombat start bench world 0.5 -60 0.5 $scenario $seed" "$HOME_DIR/start.json"
  lines "$HOME_DIR/start.json" >&2
  grep -q "开局 bench" "$HOME_DIR/start.json" || die "开局失败（见 $HOME_DIR/start.json）"
  say_or_die "tp $ACCOUNT 0.5 -55 13.5 180 22" /dev/null
  for ((i=0; i<=8; i++)); do
    st="$(bench_state)"
    [ "$st" = running/running ] || die "未能取得运行中画面，局状态 $st"
    [ $i -ge 8 ] && break
    mctp wait 1 >/dev/null
  done
  log "局状态：$st"
  out="$shots/$ts-$scenario-mid.png"
  mctp screenshot --output "$out" >"$HOME_DIR/screenshot-mid.json" && [ -s "$out" ] || die "中段截图失败"
  log "截图（中段）：$out"
  i=0
  while :; do
    st="$(bench_state)"
    case "$st" in
      running/running) ;;
      finished/finished|closed/finished) break ;;
      *) die "局未正常结束，状态 $st" ;;
    esac
    i=$((i + 1)); [ $i -le 240 ] || die "240 秒内没有结束（最后状态：${st:-无}）"
    mctp wait 1 >/dev/null
  done
  log "局状态：$st"
  end="$shots/$ts-$scenario-end.png"
  mctp screenshot --output "$end" >"$HOME_DIR/screenshot-end.json" && [ -s "$end" ] || die "结束截图失败"
  log "截图（结束）：$end"
  say_or_die "studiocombat status bench" "$HOME_DIR/status.json"
  lines "$HOME_DIR/status.json" | grep -E "^(state|result|tick|digest|outcome):" >&2 \
    || die "状态输出里没有结算信息（见 $HOME_DIR/status.json）"
  say_or_die "studiocombat stop bench force" "$HOME_DIR/stop.json"
  lines "$HOME_DIR/stop.json" | grep -v actor-perf >&2 || true
  grep -qE "已强制停止并回收|本局已回收" "$HOME_DIR/stop.json" || die "强制回收没有确认（见 $HOME_DIR/stop.json）"
  mctp wait 1 >/dev/null
  say_or_die "studiocombat residue" "$HOME_DIR/residue.json"
  lines "$HOME_DIR/residue.json" >&2
  check_residue "$HOME_DIR/residue.json"
  check_outcome "$HOME_DIR/status.json" "$digest" "$tick"
  log "无残留，实体、效果、血条、任务及区块票据计数均为 0"
  echo "$out"
  echo "$end"
}

cmd_mods_probe() {
  local dir="$CACHE/mods/fabric-api" meta url sha file
  guard probe
  protect_launch
  need curl; need java; need shasum
  mkdir -p "$dir" "$HOME_DIR/screens"
  ensure_client
  meta="$(curl -fsSL --retry 3 --http1.1 -A "$UA" "https://api.modrinth.com/v2/project/fabric-api/version?game_versions=%5B%22$MC_VERSION%22%5D&loaders=%5B%22fabric%22%5D")"
  url="$(echo "$meta" | jq -r '.[0].files[] | select(.primary) | .url')"
  file="$(echo "$meta" | jq -r '.[0].files[] | select(.primary) | .filename')"
  sha="$(echo "$meta" | jq -r '.[0].files[] | select(.primary) | .hashes.sha512')"
  [[ "$file" = *.jar && "$file" != */* && "$url" = https://* && "$sha" =~ ^[0-9a-f]{128}$ ]] \
    || die "Modrinth 没有返回 $MC_VERSION 的 Fabric API"
  if [ ! -f "$dir/$file" ] || [ "$(shasum -a 512 "$dir/$file" | cut -d' ' -f1)" != "$sha" ]; then
    rm -f "$dir"/*.jar
    log "下载 $file"
    curl -fsSL --retry 3 --http1.1 -A "$UA" -o "$dir/$file.part" "$url"
    [ "$(shasum -a 512 "$dir/$file.part" | cut -d' ' -f1)" = "$sha" ] || { rm -f "$dir/$file.part"; die "$file 的 sha512 不一致"; }
    mv "$dir/$file.part" "$dir/$file"
  fi
  local gd; gd="$(client_game_dir)"
  ls "$gd/mods" > "$HOME_DIR/mods-probe-instance-mods.txt"
  if grep -qi "fabric-api" "$HOME_DIR/mods-probe-instance-mods.txt"; then
    die "实例 mods/ 里已有 Fabric API，无法证明是从额外目录加载的"
  fi
  log "实例 mods/ 内容：$(tr '\n' ' ' < "$HOME_DIR/mods-probe-instance-mods.txt")"
  guard stop-client
  launch_client "$dir"
  local latest="$gd/logs/latest.log"
  grep -A200 -m1 "Loading [0-9]* mods" "$latest" | grep -E "^\s+[-|\\\\]" > "$HOME_DIR/mods-probe-loaded.txt" || true
  grep -m1 "Loading [0-9]* mods" "$latest" >&2 || true
  if grep -qE "fabric-api " "$HOME_DIR/mods-probe-loaded.txt"; then
    log "通过：Fabric API 从额外目录 $dir 加载（见 $HOME_DIR/mods-probe-loaded.txt）"
    grep -E "fabric-api |mct" "$HOME_DIR/mods-probe-loaded.txt" >&2
    mctp screenshot --output "$HOME_DIR/screens/mods-probe.png" >/dev/null || true
    jq -n --arg dir "$dir" --arg jar "$file" --arg sha512 "$sha" \
      --arg instanceMods "$(tr '\n' ' ' < "$HOME_DIR/mods-probe-instance-mods.txt")" \
      --arg loaded "$(grep -m1 "Loading [0-9]* mods" "$latest" | sed 's/.*Loading \([0-9]*\) mods.*/\1/')" \
      --arg fabricApi "$(grep -m1 -E '^\s+- fabric-api ' "$HOME_DIR/mods-probe-loaded.txt" | sed 's/^[[:space:]]*- //')" \
      '{ok: true, method: "JAVA_TOOL_OPTIONS=-Dfabric.addMods=<dir>，仅作用于 mct client launch", extraModsDir: $dir, jar: $jar, sha512: $sha512,
        instanceModsDir: $instanceMods, loadedModCount: ($loaded | tonumber), fabricApi: $fabricApi}' > "$HOME_DIR/mods-probe.json"
    cat "$HOME_DIR/mods-probe.json"
    trap - EXIT INT TERM HUP
  else
    die "客户端进服了，但加载列表里没有 fabric-api（见 ${latest}）"
  fi
}

cmd_mct() {
  local arg
  case "${1:-}" in
    down) [ "$#" = 1 ] || die "请使用 bench.sh down"; guard down; return ;;
    client) case "${2:-}" in search|list|wait-ready|respawn|reconnect) ;; *) die "请用 bench.sh up/down 管理客户端" ;; esac ;;
    server)
      case "${2:-}" in
        exec) ;;
        status) [ "$#" -eq 2 ] || die "server status 不接受其他目标" ;;
        *) die "请用 bench.sh up/down 管理服务器" ;;
      esac ;;
    events)
      for arg in "$@"; do
        case "$arg" in --file|--file=*) die "events 只允许使用本实例的事件文件" ;; esac
      done ;;
    info|schema|chat|input|move|look|position|rotation|block|entity|inventory|gui|image|screenshot|record|screen|hud|status|sign|book|resourcepack|combat|craft|recipe|anvil|enchant|trade|wait|wait-log) ;;
    *) die "不支持的 mct 命令，请用 bench.sh up/down 管理测试台" ;;
  esac
  for arg in "$@"; do
    case "$arg" in --project|--project=*|--profile|--profile=*|--server|--server=*|--address|--address=*|--client|--client=*) die "不能覆盖测试台目标" ;; esac
  done
  guard status >/dev/null
  mctp "$@"
}

need python3; need ps; need lsof; need jq; need mct
lock_bench
case "${1:-}" in
  up) shift; cmd_up "$@" ;;
  scenario) shift; cmd_scenario "$@" ;;
  mct) shift; cmd_mct "$@" ;;
  mods-probe) shift; cmd_mods_probe "$@" ;;
  status|down) guard "$1" ;;
  *) sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
