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

/**
 * 一份 AI 运行时配置在开局那一刻的完整快照：配置本身和它引用的 encounter、档案、队伍协调器的原始文本，
 * 键是相对配置目录的规范路径（不含 {@code ..}）。开局之后服务器上的文件怎么改都不影响本局、导出和复演。
 *
 * <p>{@link #cfg()} 是同一批字节加载出的 {@link RuntimeConfig}，只在主线程的本局使用；
 * 复演一律把字节落到新目录再重新加载，并要求指纹完全一致。
 */
public record AiBundle(String name, String entry, String encounterPath, Map<String, String> files, RuntimeConfig cfg,
                       List<Diagnostic> warnings) {

    public AiBundle {
        files = java.util.Collections.unmodifiableMap(new TreeMap<>(files));
        warnings = List.copyOf(warnings);
    }

    public String encounterText() { return files.get(encounterPath); }

    public String configText() { return files.get(entry); }

    /** 配置自带的场景：名字取 encounter 文件名，来源标为 ai:<配置名>/<相对路径>（不含服务器路径）。 */
    public ScenarioSource scenario() {
        return new ScenarioSource(Scenarios.baseName(Path.of(encounterPath)), "ai:" + name + "/" + encounterPath, encounterText());
    }

    /** 相对路径 → sha256（导出清单与离线校验用）。 */
    public Map<String, String> sha256() {
        Map<String, String> m = new TreeMap<>();
        files.forEach((k, v) -> m.put(k, Rerun.sha256(v)));
        return m;
    }

    /** 指纹（config/encounter/各档案的内容哈希与 combined）。 */
    public Map<String, Object> fingerprint() { return cfg.fingerprintJson(); }

    public String combined() { return cfg.fingerprint; }

    /** 把快照字节写到 dir 下（保持相对布局），返回配置入口文件。写前逐个校验路径不越出 dir。 */
    public Path materialize(Path dir) throws IOException {
        Path root = dir.toAbsolutePath().normalize();
        for (Map.Entry<String, String> f : files.entrySet()) {
            Path p = inside(root, f.getKey());
            Files.createDirectories(p.getParent());
            Files.writeString(p, f.getValue(), StandardCharsets.UTF_8);
        }
        return inside(root, entry);
    }

    /** 相对路径必须落在 root 内（不能是绝对路径，不能借 .. 越出）。 */
    public static Path inside(Path root, String rel) throws IOException {
        if (rel == null || rel.isEmpty() || rel.contains("\\") || rel.startsWith("/")) throw new IOException("非法相对路径 " + rel);
        Path p = root.resolve(rel).normalize();
        if (!p.startsWith(root) || p.equals(root)) throw new IOException("路径越出目录：" + rel);
        return p;
    }

    /** 绑定一览：角色/召唤模板 → 各阶段档案（相对路径、档案 id、内容哈希）或 core。 */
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

    /** 引用到的全部相对路径：配置、encounter、档案、队伍协调器文件。 */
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
