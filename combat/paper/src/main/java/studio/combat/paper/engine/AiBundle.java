package studio.combat.paper.engine;

import studio.combat.ai.bridge.runtime.RuntimeConfig;
import studio.combat.model.Diagnostic;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;

public record AiBundle(String name, String entry, String encounterPath, Map<String, String> files, RuntimeConfig cfg,
                       List<Diagnostic> warnings) {

    public AiBundle {
        files = java.util.Collections.unmodifiableMap(new TreeMap<>(files));
        warnings = List.copyOf(warnings);
    }

    public String encounterText() { return files.get(encounterPath); }

    public String configText() { return files.get(entry); }

    public ScenarioSource scenario() {
        return new ScenarioSource(Scenarios.baseName(Path.of(encounterPath)), "ai:" + name + "/" + encounterPath, encounterText());
    }

    public Map<String, String> sha256() {
        Map<String, String> m = new TreeMap<>();
        files.forEach((k, v) -> m.put(k, Rerun.sha256(v)));
        return m;
    }

    public Map<String, Object> fingerprint() { return cfg.fingerprintJson(); }

    public String combined() { return cfg.fingerprint; }

    public Path materialize(Path dir) throws IOException {
        Path root = dir.toAbsolutePath().normalize();
        for (Map.Entry<String, String> f : files.entrySet()) {
            Path p = inside(root, f.getKey());
            Files.createDirectories(p.getParent());
            Files.writeString(p, f.getValue(), StandardCharsets.UTF_8);
        }
        return inside(root, entry);
    }

    public static Path inside(Path root, String rel) throws IOException {
        if (rel == null || rel.isEmpty() || rel.contains("\\") || rel.startsWith("/")) throw new IOException("非法相对路径 " + rel);
        Path p = root.resolve(rel).normalize();
        if (!p.startsWith(root) || p.equals(root)) throw new IOException("路径越出目录：" + rel);
        return p;
    }

    public Map<String, Object> bindings() {
        Map<String, Object> m = new LinkedHashMap<>();
        Map<String, Object> actors = new LinkedHashMap<>();
        cfg.actors.forEach((k, b) -> actors.put(k, binding(b)));
        Map<String, Object> templates = new LinkedHashMap<>();
        cfg.templates.forEach((k, b) -> templates.put(k, binding(b)));
        m.put("actors", actors);
        m.put("templates", templates);
        return m;
    }

    private static Object binding(RuntimeConfig.Binding b) {
        Map<String, Object> ph = new LinkedHashMap<>();
        b.phases().forEach((phase, r) -> ph.put(phase, r == null ? "core" : r.path() + " (" + r.profileId() + " #" + r.hash() + ")"));
        return ph.size() == 1 && ph.containsKey("*") ? ph.get("*") : ph;
    }

    static List<String> referenced(RuntimeConfig cfg, String entryName) {
        List<String> out = new ArrayList<>();
        out.add(entryName);
        out.add(cfg.encounterPath);
        for (RuntimeConfig.Binding b : cfg.actors.values()) for (RuntimeConfig.ProfileRef r : b.phases().values()) if (r != null) out.add(r.path());
        for (RuntimeConfig.Binding b : cfg.templates.values()) for (RuntimeConfig.ProfileRef r : b.phases().values()) if (r != null) out.add(r.path());
        for (RuntimeConfig.TeamSpec t : cfg.teams.values()) if (t.path() != null) out.add(t.path());
        return out;
    }
}
