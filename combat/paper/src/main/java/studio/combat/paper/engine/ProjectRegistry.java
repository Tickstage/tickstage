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
    public record Snapshot<S>(S settings, FxMap fallback, Map<String, ScenarioSource> scenarios, Map<String, Project> projects) {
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
        Path projectDir = root.resolve("projects");
        if (Files.exists(projectDir)) try (var dirs = Files.list(projectDir)) {
            for (Path dir : dirs.filter(Files::isDirectory).sorted().toList()) {
                try {
                    readProject(dir, projects, sources, checkItem, errors);
                } catch (IOException | RuntimeException e) {
                    report(errors, dir.getFileName().toString(), e);
                }
            }
        }
        if (!errors.isEmpty()) throw new IllegalArgumentException(String.join("\n", errors));
        Snapshot<S> next = new Snapshot<>(settings, fallback, Collections.unmodifiableMap(sources), Map.copyOf(projects));
        stopAll.run();
        ActorPack.clearCache();
        current = next;
    }

    private static void report(List<String> errors, String name, Exception e) {
        if (e instanceof EncounterException ex) ex.diagnostics().forEach(d -> errors.add(name + " " + d.path() + " " + d.message()));
        else errors.add(name + " " + e.getMessage());
    }

    private static void readProject(Path dir, Map<String, Project> projects, Map<String, ScenarioSource> sources,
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
                if (sources.putIfAbsent(name, src) != null) throw new IllegalArgumentException("场景重复");
                projects.put(name, new Project(src, rules, fx, actors));
            } catch (IOException | RuntimeException e) {
                report(errors, name, e);
            }
        }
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
