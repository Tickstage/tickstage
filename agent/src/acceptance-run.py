"""One detached final-acceptance job. No daemon, shell or caller-supplied command."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

TIMEOUT = 30 * 60


def digest(file):
    with file.open("rb") as stream:
        return hashlib.sha256(stream.read()).hexdigest()


def atomic(name, value):
    tmp = Path(name + ".tmp")
    with tmp.open("x") as stream:
        json.dump(value, stream)
    tmp.replace(name)


def snapshot(identity):
    source = Path.cwd().parents[2] / identity["package"] / "package"
    bundle = Path.cwd() / "bundle"
    shutil.copytree(source, bundle, symlinks=True)
    files = []
    for path in sorted(bundle.rglob("*"), key=lambda p: p.relative_to(bundle).parts):
        if path.is_symlink():
            raise ValueError("快照含链接")
        if path.is_file():
            files.append([path.relative_to(bundle).as_posix(), digest(path)])
    encoded = json.dumps(files, ensure_ascii=False, separators=(",", ":")).encode()
    if hashlib.sha256(encoded).hexdigest() != identity["bundleSha256"]:
        raise ValueError("复制期间交付包已变化")
    return bundle


def capture(job, lock):
    plan = job["plan"]
    script = Path(os.environ["STUDIO_ROOT"]) / "delivery/live-preview/live.py"
    player = Path(os.environ["TICKSTAGE_FX_PLUGIN"])
    report = Path("capture/report.json")
    result = {"runId": job["runId"], "planKey": job["planKey"], "ok": False}

    def check_inputs():
        if digest(script) != plan["backendSha256"] or digest(player) != plan["playerSha256"]:
            raise ValueError("验收后端或播放器已变化")

    try:
        check_inputs()
        bundle = snapshot(plan["identity"])
        profile = plan["profile"]
        offline = Path.cwd() / "offline"
        source = Path.cwd().parents[2] / plan["offline"]
        files = [("layers.json", profile["layersSha256"]), ("report.json", profile["offlineReportSha256"])]
        files.extend((f["path"], f["sha256"]) for f in profile["frames"])
        for name, expected in files:
            dest = offline / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source / name, dest, follow_symlinks=False)
            if dest.is_symlink() or digest(dest) != expected:
                raise ValueError("复制期间离线画面已变化")
        args = [sys.executable, "-B", str(script), "capture", "--final-acceptance",
                "--bundle", str(bundle), "--offline", str(offline), "--out", str(Path.cwd() / "capture"),
                "--plugin", str(player), "--paper-runtime", os.environ["TICKSTAGE_PAPER_RUNTIME"],
                "--client-cache", os.environ["TICKSTAGE_CLIENT_CACHE"]]
        with open("backend.log", "xb") as log:
            child = subprocess.Popen(args, cwd=script.parent.parent.parent, stdout=log, stderr=log,
                                     stdin=subprocess.DEVNULL, pass_fds=(lock,))
            try:
                result["exitCode"] = child.wait(TIMEOUT + profile["frames"][-1]["tick"] / 10)
            except subprocess.TimeoutExpired:
                child.terminate()
                try:
                    child.wait(30)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
                raise ValueError("最终验收超时")
        check_inputs()
        if report.parent.is_symlink() or report.is_symlink() or not report.is_file():
            raise ValueError("验收后端未生成有效报告")
        result["reportSha256"] = digest(report)
        result["ok"] = result["exitCode"] == 0
        if result["ok"]:
            review = report.parent / "review" / "review.json"
            if review.parent.is_symlink() or review.is_symlink() or not review.is_file():
                raise ValueError("缺少本次对照图索引")
            result["reviewSha256"] = digest(review)
    except Exception as exc:
        result["ok"] = False
        result["error"] = str(exc)[:500]
    atomic("exit.json", result)


def launch():
    # flock 随进程退出释放。父进程、一次性监督进程和捕获进程共用同一打开描述符。
    with open(__file__, "rb") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print(json.dumps({"busy": True}))
            return
        job = json.load(sys.stdin)
        Path(job["runId"]).mkdir(mode=0o700)
        os.chdir(job["runId"])
        child = subprocess.Popen([sys.executable, "-IB", __file__, str(lock.fileno()), json.dumps(job)],
                                 pass_fds=(lock.fileno(),), start_new_session=True,
                                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        atomic("job.json", {**job, "pid": child.pid})
        print(json.dumps({"pid": child.pid}))


if __name__ == "__main__":
    if len(sys.argv) == 1:
        launch()
    else:
        capture(json.loads(sys.argv[2]), int(sys.argv[1]))
