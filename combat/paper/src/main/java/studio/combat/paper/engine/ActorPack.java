package studio.combat.paper.engine;

import studio.combat.json.Json;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * 角色包索引（{@code plugins/StudioCombat/actor-pack/actors.json}，格式 {@code studio.actorpack.server} v1）。
 * 目录不存在时 {@link #load} 返回 null，表现层保持原有方块外观；索引或某个骨架损坏时只跳过坏条目，
 * 问题列在 {@link #problems()}，其余角色照常使用。
 */
public final class ActorPack {
    public record Entry(String id, ActorRig rig, List<String> models, List<String> roles) {}

    private final List<Entry> entries;
    private final List<String> problems;
    private final int maxEntitiesPerSession, updateEveryTicks;
    private final String packSha1, mergedSha1;

    private ActorPack(List<Entry> entries, List<String> problems, int maxEntities, int every, String sha1, String mergedSha1) {
        this.entries = List.copyOf(entries);
        this.problems = List.copyOf(problems);
        this.maxEntitiesPerSession = maxEntities;
        this.updateEveryTicks = every;
        this.packSha1 = sha1;
        this.mergedSha1 = mergedSha1;
    }

    public List<Entry> entries() { return entries; }
    public List<String> problems() { return problems; }
    public int maxEntitiesPerSession() { return maxEntitiesPerSession; }
    public int updateEveryTicks() { return updateEveryTicks; }
    /** 独立角色包 zip 的 sha1；与 rune_crystal 等合并时另见 {@link #mergedSha1()}（可能为空）。 */
    public String packSha1() { return packSha1; }
    public String mergedSha1() { return mergedSha1; }

    /** 先按 model id 精确匹配（忽略大小写），再按 role。 */
    public Entry resolve(String model, String role) {
        String m = model == null ? "" : model.toLowerCase(Locale.ROOT);
        String r = role == null ? "" : role.toLowerCase(Locale.ROOT);
        if (!m.isEmpty()) for (Entry e : entries) if (e.models.contains(m)) return e;
        if (!r.isEmpty()) for (Entry e : entries) if (e.roles.contains(r)) return e;
        return null;
    }

    public static ActorPack load(Path dir) {
        Path index = dir.resolve("actors.json");
        if (!Files.isRegularFile(index)) return null;
        List<String> problems = new ArrayList<>();
        Object root;
        try {
            root = Json.parse(Files.readString(index));
        } catch (IOException | Json.ParseException e) {
            problems.add("actors.json 无法读取：" + e.getMessage());
            return new ActorPack(List.of(), problems, 0, 2, "", "");
        }
        if (!(root instanceof Map<?, ?> o) || !"studio.actorpack.server".equals(o.get("format")) || !Long.valueOf(1).equals(o.get("version"))) {
            problems.add("actors.json 不是 studio.actorpack.server v1");
            return new ActorPack(List.of(), problems, 0, 2, "", "");
        }
        int maxEntities = 240, every = 2;
        if (o.get("limits") instanceof Map<?, ?> l) {
            if (l.get("maxEntitiesPerSession") instanceof Long n) maxEntities = (int) Math.max(8, Math.min(2048, n));
            if (l.get("updateEveryTicks") instanceof Long n) every = (int) Math.max(1, Math.min(10, n));
        }
        String sha1 = o.get("resourcePack") instanceof Map<?, ?> rp && rp.get("sha1") instanceof String s ? s : "";
        String merged = o.get("mergedResourcePack") instanceof Map<?, ?> mp && mp.get("sha1") instanceof String s ? s : "";
        List<Entry> entries = new ArrayList<>();
        if (o.get("actors") instanceof List<?> list) {
            for (Object a : list) {
                if (!(a instanceof Map<?, ?> am) || !(am.get("id") instanceof String id) || !(am.get("rig") instanceof String rel)) {
                    problems.add("actors 条目缺少 id/rig，已跳过");
                    continue;
                }
                Path rigPath = dir.resolve(rel).normalize();
                if (Path.of(rel).isAbsolute() || !rigPath.startsWith(dir.normalize())) {
                    problems.add(id + "：rig 路径越出 actor-pack 目录，已跳过");
                    continue;
                }
                try {
                    if (!rigPath.toRealPath().startsWith(dir.toRealPath())) throw new IOException("rig 路径越界");
                    ActorRig rig = ActorRig.parse(Files.readString(rigPath), rel);
                    entries.add(new Entry(id, rig, lower(am.get("models")), lower(am.get("roles"))));
                } catch (IOException e) {
                    problems.add(id + "：缺少骨架文件 " + rel + "（回退方块外观）");
                } catch (ActorRig.RigException e) {
                    problems.add(id + "：骨架无效 " + e.getMessage() + "（回退方块外观）");
                }
            }
        } else {
            problems.add("actors.json 缺少 actors 数组");
        }
        return new ActorPack(entries, problems, maxEntities, every, sha1, merged);
    }

    private static List<String> lower(Object v) {
        List<String> out = new ArrayList<>();
        if (v instanceof List<?> l) for (Object x : l) if (x instanceof String s) out.add(s.toLowerCase(Locale.ROOT));
        return List.copyOf(out);
    }

    // ------------------------------------------------------------------ cache

    private static Path cachedDir;
    private static String cachedStamp;
    private static ActorPack cached;

    /** 按目录内文件的修改时间缓存；返回的 {@code fresh} 为 true 表示这次重新读取（调用方据此只告警一次）。 */
    public record Loaded(ActorPack pack, boolean fresh) {}

    public static synchronized Loaded loadCached(Path dir) {
        String stamp = stamp(dir);
        if (dir.equals(cachedDir) && stamp.equals(cachedStamp)) return new Loaded(cached, false);
        cachedDir = dir;
        cachedStamp = stamp;
        cached = load(dir);
        return new Loaded(cached, true);
    }

    static synchronized void clearCache() {
        cachedDir = null;
        cachedStamp = null;
        cached = null;
    }

    private static String stamp(Path dir) {
        StringBuilder b = new StringBuilder();
        try (var s = Files.walk(dir, 2)) {
            s.filter(Files::isRegularFile).sorted().forEach(p -> {
                try {
                    b.append(p).append('@').append(Files.getLastModifiedTime(p).toMillis()).append('#').append(Files.size(p)).append(';');
                } catch (IOException ignored) {
                    b.append(p).append("@?;");
                }
            });
        } catch (IOException e) {
            return "absent";
        }
        return b.toString();
    }
}
