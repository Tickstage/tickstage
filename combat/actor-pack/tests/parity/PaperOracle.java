// Test-only bridge. Compile with the repository's core + Paper engine source path.
// No Bukkit, Minecraft, server process, game assets or installed plugin required.
import java.io.*;
import java.nio.file.*;
import java.util.*;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.paper.engine.*;

@SuppressWarnings("unchecked")
public final class PaperOracle {
    // Same boundary as ItemDisplayParts. Only the entity API is replaced.
    private static final class Parts implements ActorModels.Spawned {
        final RigActor target;
        final float[][] sent;
        double x, y, z;
        float yaw;
        boolean hidden;
        int start, sentTick, sentFrame;
        String action;

        Parts(ActorRig rig, float[][] initial, ActorFrame f, int step) {
            target = new RigActor(rig, step);
            sent = new float[initial.length][];
            for (int i = 0; i < sent.length; i++) sent[i] = initial[i].clone();
            x = f.x(); y = f.y(); z = f.z(); yaw = f.yaw();
        }

        public void transform(int part, float[] m, int interp) { sent[part] = m.clone(); }
        public void move(double x, double y, double z, float yaw) {
            double dx = x - this.x, dy = y - this.y, dz = z - this.z;
            if (dx*dx + dy*dy + dz*dz < 1e-6 && Math.abs(this.yaw - yaw) < 0.05f) return;
            this.x = x; this.y = y; this.z = z; this.yaw = yaw;
        }
        public void hidden(boolean hide) { hidden = hide; }
        public void glow(int rgb) {}
        public boolean valid() { return true; }
        public void remove() {}
        public int live() { return sent.length + 1; }
        public void plate(double x, double y, double z, float yaw, String label) {}
    }

    // Replay-space world (server arena translation removed). Yaw 90 sends +Z to -X.
    static List<double[]> world(float[][] local, double x, double y, double z, float yaw) {
        double a = Math.toRadians(yaw), c = Math.cos(a), s = Math.sin(a);
        var out = new ArrayList<double[]>();
        for (float[] m : local) {
            double[] w = new double[12];
            for (int j = 0; j < 4; j++) {
                w[j] = c*m[j] - s*m[8+j];
                w[4+j] = m[4+j];
                w[8+j] = s*m[j] + c*m[8+j];
            }
            w[3] += x; w[7] += y; w[11] += z;
            out.add(w);
        }
        return out;
    }

    public static void main(String[] args) throws Exception {
        ActorPack pack = ActorPack.load(Path.of(args[0]));
        if (pack == null || !pack.problems().isEmpty()) throw new IOException("invalid pack: " + (pack == null ? args[0] : pack.problems()));
        var replay = (Map<String,Object>) Json.parse(Files.readString(Path.of(args[1])));
        var looks = new HashMap<String,ActorLook>();
        for (var def : (List<Map<String,Object>>) replay.get("actors")) {
            looks.put((String) def.get("id"), new ActorLook("", "", "", 1, 1, 0, false, false,
                    (String) def.get("model"), (String) def.get("role")));
        }
        var active = new LinkedHashMap<String,Parts>();
        var actors = new ActorModels(pack, (rig, init, f, step) -> {
            var parts = new Parts(rig, init, f, step);
            active.put(f.label(), parts);
            return parts;
        }, warning -> { throw new AssertionError(warning); }, "offline");
        try (var writer = Files.newBufferedWriter(Path.of(args[2]))) {
            for (var frame : (List<Map<String,Object>>) replay.get("frames")) {
                int tick = ((Number)frame.get("tick")).intValue();
                actors.beginTick();
                var rows = new LinkedHashMap<String,Object>();
                for (var state : (List<Map<String,Object>>) frame.get("actors")) {
                    String id = (String) state.get("id");
                    var p = (List<Number>) state.get("pos");
                    var f = new ActorFrame(p.get(0).doubleValue(), p.get(1).doubleValue(), p.get(2).doubleValue(),
                            ((Number) state.getOrDefault("yaw", 0)).floatValue(), (String) state.getOrDefault("action", "idle"),
                            ((Number) state.getOrDefault("progress", -1)).doubleValue(), !Boolean.FALSE.equals(state.get("alive")),
                            1, id, -1, Boolean.TRUE.equals(state.get("bodyHidden")), tick);
                    boolean wasHidden = active.containsKey(id) && active.get(id).hidden;
                    if (!actors.update(id, f) && !actors.spawn(id, looks.get(id), f)) throw new AssertionError(id);
                    var b = active.get(id);
                    var rig = b.target.rig();
                    var target = b.target.pose(f);
                    String action = actors.action(id);
                    boolean changed = !action.equals(b.action);
                    if (changed) { b.start = tick; b.action = action; }
                    var clip = rig.clipFor(action);
                    int index = clip == null ? -1 : clip.frameAt(tick - b.start, f.progress());
                    // The public engine exposes the actual matrices, but no last-sent frame number.
                    if (!b.hidden && (wasHidden || changed || tick - b.sentTick >= pack.updateEveryTicks())) {
                        b.sentTick = tick;
                        b.sentFrame = index;
                    }
                    var row = new LinkedHashMap<String,Object>();
                    row.put("id", rig.id()); row.put("action", action); row.put("start", b.start);
                    row.put("frame", index); row.put("sentFrame", b.sentFrame); row.put("hidden", b.hidden);
                    row.put("clip", clip == null ? null : clip.key());
                    row.put("pose", world(target, f.x(), f.y(), f.z(), f.yaw()));
                    row.put("sent", world(b.sent, b.x, b.y, b.z, b.yaw));
                    row.put("poseRoot", new double[]{f.x(), f.y(), f.z(), f.yaw()});
                    row.put("sentRoot", new double[]{b.x, b.y, b.z, b.yaw});
                    rows.put(id, row);
                }
                // Presenter.actors removes absentees after all of this tick's spawns.
                for (var it = active.keySet().iterator(); it.hasNext();) {
                    String id = it.next();
                    if (!rows.containsKey(id)) {
                        if (!actors.remove(id)) throw new AssertionError(id);
                        it.remove();
                    }
                }
                if (actors.actors() != rows.size()) throw new AssertionError(tick);
                writer.write(JsonWriter.write(List.of(tick, rows)));
                writer.newLine();
            }
        }
        actors.dispose();
    }
}
