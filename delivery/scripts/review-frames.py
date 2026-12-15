"""Review the same nominal frames from two compare-real.py runs (Pillow, ffmpeg).

No scoring changes, frame search, or time alignment. The foreground below is a
separate diagnostic on raw RGB. The original gates include a YUV round-trip.
"""
import argparse
import json
from pathlib import Path
import subprocess

from PIL import Image, ImageChops, ImageDraw, ImageStat


def real_frames(video, indices, size):
    expression = "+".join(f"eq(n\\,{i})" for i in sorted(indices))
    w, h = size
    cmd = ["ffmpeg", "-v", "error", "-i", str(video), "-vf",
           f"select={expression},scale={w}:{h}:flags=area", "-fps_mode", "passthrough",
           "-frames:v", str(len(indices)), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE) as stream:
        for index in sorted(indices):
            yield index, Image.frombytes("RGB", size, stream.stdout.read(w*h*3))
        if stream.wait():
            raise ValueError(f"decode failed: {video}")


def reduce_frame(path, size):
    with Image.open(path) as image:
        if image.width * size[1] != size[0] * image.height:
            raise ValueError(f"aspect mismatch: {path}")
        return image.convert("RGB").resize(size, Image.Resampling.BOX)


def mean(image):
    return [round(n, 3) for n in ImageStat.Stat(image).mean]


def coarse_error(real, image):
    def low(im):
        return im.resize((16, 9), Image.Resampling.BOX)
    return round(sum(mean(ImageChops.difference(low(real), low(image)))) / 3, 3)


def area(image, bg):
    r, g, b = ImageChops.difference(image, bg).split()
    return sum(ImageChops.add(ImageChops.add(r, g), b).histogram()[46:])


def panel(rows, path, width, crop=None):
    w, h = rows[0][1][0].size
    if crop:
        w, h = crop[2]-crop[0], crop[3]-crop[1]
    height = round(width*h/w)
    out = Image.new("RGB", (3*width, len(rows)*(height+22)), "#111823")
    text = ImageDraw.Draw(out)
    for i, (label, images) in enumerate(rows):
        y = i*(height+22)
        for j, (title, im) in enumerate(zip(("Recording", "Baseline", "Preview"), images)):
            text.text((j*width+6, y+4), f"{title}   {label}", fill="white")
            tile = im.crop(crop) if crop else im
            out.paste(tile.resize((width, height), Image.Resampling.LANCZOS), (j*width, y+22))
    out.save(path)


def conditions(folder):
    report = json.loads((folder/"report.json").read_text())
    layers = json.loads((folder/"layers.json").read_text())
    render = report["render"]
    lighting = report["lighting"]
    return {
        "camera": render["camera"], "size": render["size"],
        "tickOfDay": lighting["timeOfDay"], "gamma": lighting["gamma"],
        "resourcePack": report["resourcePack"]["sha256"],
        "effect": report["effect"], "playback": layers["effect"]["playbackSha256"],
        "anchor": layers["anchor"], "seed": report["particles"]["seed"],
    }


def compare(old, new, out):
    for key in ("real", "camera", "size", "timeAnchor", "frameRule", "realBackgroundFrame", "diffThreshold"):
        if old.get(key) != new.get(key):
            raise ValueError(f"incompatible {key}")
    if old["diffThreshold"] != 45:
        raise ValueError("this diagnostic requires threshold 45")
    inputs = [conditions(Path(d["after"])) for d in (old, new)]
    if inputs[0] != inputs[1]:
        raise ValueError("different offline source, camera, display size, time, brightness or seed")

    def anchors(doc):
        return [(r["tick"], r["realFrame"]["index"]) for r in doc["rows"]]
    samples = anchors(old)
    if samples != anchors(new):
        raise ValueError("frame mismatch")
    size = tuple(old["size"])
    background = old["realBackgroundFrame"]["index"]
    frames = dict(real_frames(old["real"], {background, *(f for _, f in samples)}, size))
    def load(name):
        return [reduce_frame(Path(d["after"])/"frames"/name, size) for d in (old, new)]
    bg = [frames[background], *load("background.png")]
    w, h = size
    sky = (0, 0, w, max(1, old["horizonRow"]))
    floor = (0, h*3//5, w, h)
    metrics = {"conditions": inputs[0], "sources": [old["real"], old["after"], new["after"]],
               "background": [dict(sky=mean(i.crop(sky)), floor=mean(i.crop(floor)),
                                   floorSD=round(ImageStat.Stat(i.crop(floor).convert("L")).stddev[0], 3),
                                   coarseMAE=coarse_error(bg[0], i)) for i in bg], "samples": []}
    rows = [("empty", bg)]
    for t, f in samples:
        imgs = [frames[f], *load("tick_"+str(t).replace(".", "_")+".png")]
        rows.append((f"t {t} / frame {f}", imgs))
        metrics["samples"].append(dict(tick=t, frame=f, coarseMAE=[coarse_error(imgs[0], i) for i in imgs],
                                       foreground=[area(i, b) for i, b in zip(imgs, bg)]))
    out.mkdir(parents=True, exist_ok=False)
    for n in range(0, len(rows), 4):
        panel(rows[n:n+4], out/f"sheet-{n:02d}.png", 512)
        panel(rows[n:n+4], out/f"detail-{n:02d}.png", 512, (w//2-256, h//2-172, w//2+256, h//2+172))
    (out/"review.json").write_text(json.dumps(metrics, indent=2)+"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    compare(json.loads(args.baseline.read_text()), json.loads(args.current.read_text()), args.out)
