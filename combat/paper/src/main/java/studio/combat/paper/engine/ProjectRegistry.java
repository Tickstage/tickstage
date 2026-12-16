package studio.combat.paper.engine;

import studio.combat.model.EncounterException;
import studio.combat.model.EncounterLoader;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Consumer;

public final class ProjectRegistry<S> {
    public record Project(ScenarioSource source, LiveRules rules, FxMap fx, ActorPack actors) {}
    public record Snapshot<S>(S settings, FxMap fallback, Map<String, ScenarioSource> scenarios, Map<String, Project> projects,
                              Map<String, FxMap> projectEffects, List<String> problems) {
        public ScenarioSource resolve(String name) {
            ScenarioSource src = scenarios.get(name);
            if (src == null) throw new IllegalArgumentException("未知场景 " + name + "，可用：" + scenarios.keySet());
            return src;
        }
    }

    private volatile Snapshot<S> current;
    public Snapshot<S> current() { return current; }

    public void reload(Path root, S settings, Scenarios standalone, String mapFile, Consumer<DropTable.Item> checkItem,
                       Runnable stopAll) throws IOException {
        List<String> errors = new ArrayList<>();
        Map<String, Project> projects = new LinkedHashMap<>();
        Map<String, FxMap> effects = new LinkedHashMap<>();
        Map<String, ScenarioSource> sources = new LinkedHashMap<>();
        FxMap fallback = FxMap.parse(Files.readString(root.resolve(mapFile)), mapFile);
        errors.addAll(fallback.problems());
        for (String name : standalone.list().keySet()) {
            try {
                ScenarioSource src = standalone.resolve(name);
                EncounterLoader.load(src.json());
                sources.put(name, src);
            } catch (IOException | RuntimeException e) {
                report(errors, name, e);
            }
        }
        if (!errors.isEmpty()) throw new IllegalArgumentException(String.join("\n", errors));
        List<String> problems = new ArrayList<>();
        Set<String> failed = new HashSet<>();
        Path projectDir = root.resolve("projects");
        if (Files.exists(projectDir)) try (var dirs = Files.list(projectDir)) {
            for (Path dir : dirs.filter(Files::isDirectory).sorted().toList()) {
                String id = dir.getFileName().toString();
                Map<String, Project> staged = new LinkedHashMap<>();
                List<String> local = new ArrayList<>();
                try {
                    FxMap bindings = readProject(dir, staged, checkItem, local);
                    for (String name : staged.keySet()) if (sources.containsKey(name)) local.add("场景重复 " + name);
                    if (local.isEmpty()) effects.put(id, bindings);
                } catch (IOException | RuntimeException e) {
                    report(local, id, e);
                }
                if (!local.isEmpty()) {
                    failed.add(id);
                    for (String error : local) problems.add(id + " 加载失败 " + error);
                    continue;
                }
                projects.putAll(staged);
                staged.forEach((name, project) -> sources.put(name, project.source()));
            }
        }
        if (current != null && !failed.isEmpty()) {
            if (effects.isEmpty()) throw new IllegalArgumentException(String.join("\n", problems));
            current.projectEffects().forEach((id, fx) -> {
                if (failed.contains(id)) effects.put(id, fx);
            });
            current.projects().forEach((name, project) -> {
                if (failed.contains(name.substring(0, name.indexOf(':')))) {
                    projects.put(name, project);
                    sources.put(name, project.source());
                    problems.add(name + " 保留上次有效版本");
                }
            });
        }
        Snapshot<S> next = new Snapshot<>(settings, fallback, Collections.unmodifiableMap(sources),
                Collections.unmodifiableMap(projects), Collections.unmodifiableMap(effects), List.copyOf(problems));
        // 部分加载时，已有对局继续使用开局快照。
        if (failed.isEmpty() || current == null) stopAll.run();
        ActorPack.clearCache();
        current = next;
    }

    private static void report(List<String> errors, String name, Exception e) {
        if (e instanceof EncounterException ex) ex.diagnostics().forEach(d -> errors.add(name + " " + d.path() + " " + d.message()));
        else errors.add(name + " " + e.getMessage());
    }

    private static FxMap readProject(Path dir, Map<String, Project> projects,
                                    Consumer<DropTable.Item> checkItem, List<String> errors) throws IOException {
        if (!dir.toRealPath().startsWith(dir.getParent().toRealPath())) throw new IOException("项目路径越界");
        BundleJson bundle = BundleJson.read(inside(dir, "project-bundle.json"));
        bundle.header("tickstage.studio-combat.bundle");
        String project = bundle.text("projectId");
        if (!project.equals(dir.getFileName().toString()) || !project.matches("[a-z0-9][a-z0-9_.-]*")) throw bundle.bad("projectId");
        bundle.text("packageVersion");
        if (!bundle.text("minecraft").equals("1.21.11")) throw bundle.bad("minecraft");
        BundleJson pack = bundle.child("resourcePack");
        if (!pack.text("sha1").matches("[a-fA-F0-9]{40}") || !pack.text("sha256").matches("[a-fA-F0-9]{64}"))
            throw bundle.bad("resourcePack");
        FxMap fx = FxMap.bindings(BundleJson.read(inside(dir, bundle.text("fxBindingsFile"))));
        Path actorDir = inside(dir, bundle.text("actorPackDir"));
        inside(actorDir, "actors.json");
        ActorPack actors = ActorPack.load(actorDir);
        if (actors == null) throw bundle.bad("actorPackDir");
        for (String problem : actors.problems()) errors.add(project + " " + problem);
        Set<String> actorIds = new HashSet<>();
        for (ActorPack.Entry actor : actors.entries()) {
            if (!actorIds.add(actor.id())) errors.add(project + " 重复骨架 " + actor.id());
        }
        for (FxMap.Entry entry : fx.entries().values()) {
            if (entry.bone() != null && actors.entries().stream().noneMatch(a -> a.rig().partIndex(entry.bone()) >= 0))
                errors.add(project + " " + entry.fx() + " 骨架中找不到挂点 " + entry.bone());
        }
        for (Object row : bundle.array("encounters")) {
            String id = row instanceof String s ? s : BundleJson.object("encounters", row).text("id");
            if (!id.matches("[a-z0-9][a-z0-9_.-]*")) throw bundle.bad("encounters");
            String name = project + ":" + id;
            try {
                Path file = inside(dir, "encounters/" + id + ".encounter.json");
                ScenarioSource src = new ScenarioSource(name, file.toString(), Files.readString(file));
                var enc = EncounterLoader.load(src.json());
                if (!id.equals(enc.id())) throw bundle.bad("encounters." + id);
                validateFx(name, enc.source(), fx, errors);
                LiveRules rules = LiveRules.parse(BundleJson.read(inside(dir, "encounters/" + id + ".meta.json")), enc);
                for (DropTable table : rules.drops().values()) for (var entry : table.entries()) checkItem.accept(entry.item());
                if (projects.putIfAbsent(name, new Project(src, rules, fx, actors)) != null)
                    throw new IllegalArgumentException("场景重复");
            } catch (IOException | RuntimeException e) {
                report(errors, name, e);
            }
        }
        return fx;
    }

    private static void validateFx(String name, Object node, FxMap fx, List<String> errors) {
        if (node instanceof List<?> list) {
            for (Object x : list) validateFx(name, x, fx, errors);
        } else if (node instanceof Map<?, ?> map) {
            for (var field : map.entrySet()) {
                if (!"fx".equals(field.getKey())) {
                    validateFx(name, field.getValue(), fx, errors);
                    continue;
                }
                Object value = field.getValue();
                if (value instanceof Map<?, ?> bindings) {
                    for (Object id : bindings.values()) checkFx(name, id, fx, errors);
                } else checkFx(name, value, fx, errors);
            }
        }
    }

    private static void checkFx(String name, Object id, FxMap fx, List<String> errors) {
        if (id instanceof String s && fx.get(s) == null) errors.add(name + " 缺少 FX 绑定 " + s);
    }

    private static Path inside(Path root, String relative) throws IOException {
        Path file = root.resolve(relative).normalize();
        if (Path.of(relative).isAbsolute() || !file.startsWith(root) || !file.toRealPath().startsWith(root.toRealPath()))
            throw new IllegalArgumentException("文件不在项目内 " + relative);
        return file;
    }
}
