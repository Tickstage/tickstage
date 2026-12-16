"""Compare authored material channels with the actual bone UUIDs in Ember blueprints."""
import json
from collections import defaultdict

CHANNELS = {"color": "ember_color", "opacity": "ember_opacity", "uv_offset": "ember_uv"}
CHANNELS.update({v: v for v in CHANNELS.values()})


def bones(doc):
    """Blockbench 4 stores groups inline, 5 can keep their fields in a separate table."""
    groups = {g["uuid"]: g for g in doc.get("groups", [])}
    names = {}
    pending = list(doc["outliner"])
    while pending:
        node = pending.pop()
        if not isinstance(node, dict):
            continue
        uid = node["uuid"]
        names[uid] = groups.get(uid, node)["name"]
        pending.extend(node.get("children", []))
    return names


def frames(animation, uid, keys, *, exported=False):
    for key in keys:
        channel = CHANNELS.get(key.get("channel"))
        if not channel:
            continue
        if exported and key["channel"] != channel:
            raise ValueError(f"{animation}/{uid} 材质通道未转换为 {channel}")
        yield (animation, uid, channel), (key.get("time", 0), key.get("interpolation", "linear"), key["data_points"])


def material_tracks(doc, *, exported=False):
    names = bones(doc)
    ids = {name: uid for uid, name in names.items()}
    tracks = defaultdict(list)
    for animation in doc.get("animations") or []:
        for key, animator in (animation.get("animators") or {}).items():
            if key == "effects" or animator.get("type", "bone") not in ("bone", "group"):
                continue
            uid = key if key in names else ids.get(animator.get("name"))
            if not exported and uid is None:
                continue  # An unsupported source animator may have been explicitly omitted.
            for channel, value in frames(animation["name"], uid, animator.get("keyframes") or [], exported=exported):
                if exported and (key != uid or names.get(uid) != animator.get("name")):
                    raise ValueError(f"{animation['name']}/{key} 材质动画器与骨骼 UUID 不符")
                tracks[channel].append(value)
    return tracks


def check_materials(source, sidecar, blueprint):
    names = bones(source)
    ids = {name: uid for uid, name in names.items()}
    output_names = bones(blueprint)
    expected = material_tracks(source)
    overlay = defaultdict(list)
    for animation, targets in sidecar.get("animations", {}).items():
        for bone, keys in targets.items():
            for channel, value in frames(animation, ids[bone], keys):
                overlay[channel].append(value)
    expected.update(overlay)  # A sidecar replaces one whole channel at a time.
    actual = material_tracks(blueprint, exported=True)
    for track in sorted(expected.keys() | actual.keys()):
        clip, uid, channel = track
        if names.get(uid) != output_names.get(uid) or expected.get(track) != actual.get(track):
            raise ValueError(f"{clip}/{names.get(uid, uid)}/{channel} 材质目标、时间、插值或值不符")
    return sum(map(len, expected.values()))


def inspect_materials(project, dest, output):
    root = project if project.is_dir() else project.parent
    manifest = json.loads((root / "tickstage.project.json").read_text())
    assets = list(manifest.get("models", {}).items())
    assets.extend((output["fxModels"][key], spec) for key, spec in manifest.get("fx", {}).items()
                  if spec["kind"] == "model")
    count = 0
    for name, spec in assets:
        source = json.loads((root / spec["bbmodel"]).read_text())
        sidecar = json.loads((root / spec["materialTracks"]).read_text()) if spec.get("materialTracks") else {}
        exported = json.loads((dest / "blueprints" / f"{name}.bbmodel").read_text())
        count += check_materials(source, sidecar, exported)
    return count
