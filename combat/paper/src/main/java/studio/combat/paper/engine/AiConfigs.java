package studio.combat.paper.engine;

import studio.combat.ai.bridge.runtime.RuntimeConfig;
import studio.combat.ai.json.J;
import studio.combat.json.Json;
import studio.combat.json.JsonWriter;
import studio.combat.model.Diagnostic;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Pattern;

public final class AiConfigs {
    public static final Pattern NAME = Pattern.compile("[a-z0-9][a-z0-9._-]{0,63}");
    public static final String SUFFIX = ".runtime.json";

    private final Path dir;

    public AiConfigs(Path dir) { this.dir = dir; }

    public Path dir() { return dir; }

    public static final class Invalid extends Exception {
        public final List<Diagnostic> errors, warnings;

        public Invalid(List<Diagnostic> errors, List<Diagnostic> warnings) {
            super(errors.isEmpty() ? "invalid" : errors.get(0).code() + ": " + errors.get(0).message());
            this.errors = List.copyOf(errors);
            this.warnings = List.copyOf(warnings);
        }

        static Invalid one(String code, String path, String message, String hint) {
            return new Invalid(List.of(Diagnostic.error(code, path, message, hint)), List.of());
        }
    }

    public List<String> names() {
        List<String> out = new ArrayList<>();
        if (!Files.isDirectory(dir)) return out;
        try (DirectoryStream<Path> ds = Files.newDirectoryStream(dir)) {
            for (Path p : ds) {
                String n = p.getFileName().toString();
                if (NAME.matcher(n).matches() && Files.isRegularFile(p.resolve(n + SUFFIX))) out.add(n);
            }
        } catch (IOException ignored) {
        }
        out.sort(null);
        return out;
    }

    public AiBundle load(String name) throws Invalid {
        if (name == null || !NAME.matcher(name).matches())
            throw Invalid.one("bad_ai_name", "ai:" + name, "AI 配置名只能用 a-z0-9._-（首字符字母或数字，最长 64），不接受路径",
                    "可用：" + names());
        Path base = dir.resolve(name).toAbsolutePath().normalize();
        String entryName = name + SUFFIX;
        Path entry = base.resolve(entryName);
        if (!Files.isRegularFile(entry))
            throw Invalid.one("unknown_ai_config", "ai:" + name, "没有 AI 配置 \"" + name + "\"（应为 " + dir.getFileName() + "/" + name + "/" + entryName + "）",
                    "可用：" + names());
        RuntimeConfig cfg;
        try {
            cfg = RuntimeConfig.load(entry);
        } catch (RuntimeConfig.Invalid e) {
            throw new Invalid(e.errors, e.warnings);
        } catch (IOException e) {
            throw Invalid.one("io", entryName, "读取失败：" + e, null);
        }
        List<Diagnostic> errs = new ArrayList<>();
        Path real;
        try {
            real = base.toRealPath();
        } catch (IOException e) {
            throw Invalid.one("io", name, "读取失败：" + e, null);
        }
        Map<String, String> files = new LinkedHashMap<>();
        String encRel = null;
        for (String ref : AiBundle.referenced(cfg, entryName)) {
            Path p = base.resolve(ref).normalize();
            String rel = base.relativize(p).toString().replace('\\', '/');
            if (!p.startsWith(base) || p.equals(base)) {
                errs.add(Diagnostic.error("ai_path_escape", ref, "引用 " + ref + " 越出配置目录 " + name + "/",
                        "把引用的档案/场景/队伍文件复制进 " + name + "/ 目录，用目录内的相对路径"));
                continue;
            }
            if (ref.equals(cfg.encounterPath)) encRel = rel;
            if (files.containsKey(rel)) continue;
            try {
                if (!p.toRealPath().startsWith(real)) {
                    errs.add(Diagnostic.error("ai_path_escape", ref, ref + " 经符号链接指向配置目录之外", "用真实文件代替符号链接"));
                    continue;
                }
                files.put(rel, Files.readString(p, StandardCharsets.UTF_8));
            } catch (NoSuchFileException e) {
                errs.add(Diagnostic.error("ai_changed_during_load", ref, ref + " 在加载期间消失", "稍后重试"));
            } catch (IOException e) {
                errs.add(Diagnostic.error("io", ref, "读取失败：" + e, null));
            }
        }
        if (!errs.isEmpty()) throw new Invalid(errs, cfg.warnings);
        Map<String, Object> fp = cfg.fingerprintJson();
        @SuppressWarnings("unchecked") Map<String, Object> profiles = (Map<String, Object>) fp.get("profiles");
        check(errs, entryName, fp.get("config"), RuntimeConfig.hash(files.get(entryName)));
        check(errs, encRel, cfg.encounterHash, RuntimeConfig.hash(files.get(encRel)));
        for (RuntimeConfig.Binding b : cfg.actors.values()) profileHashes(errs, b, base, files);
        for (RuntimeConfig.Binding b : cfg.templates.values()) profileHashes(errs, b, base, files);
        for (RuntimeConfig.TeamSpec t : cfg.teams.values()) {
            if (t.path() == null) continue;
            String rel = base.relativize(base.resolve(t.path()).normalize()).toString().replace('\\', '/');
            String text = files.get(rel);
            String h;
            try {
                h = RuntimeConfig.hash(JsonWriter.write(J.obj(Json.parse(text), rel)));
            } catch (RuntimeException e) {
                h = "unparseable";
            }
            check(errs, rel, profiles.get("team:" + t.path()), h);
        }
        if (!errs.isEmpty()) throw new Invalid(errs, cfg.warnings);
        return new AiBundle(name, entryName, encRel, files, cfg, cfg.warnings);
    }

    private static void profileHashes(List<Diagnostic> errs, RuntimeConfig.Binding b, Path base, Map<String, String> files) {
        for (RuntimeConfig.ProfileRef r : b.phases().values()) {
            if (r == null) continue;
            String rel = base.relativize(base.resolve(r.path()).normalize()).toString().replace('\\', '/');
            check(errs, rel, r.hash(), RuntimeConfig.hash(files.get(rel)));
        }
    }

    private static void check(List<Diagnostic> errs, String rel, Object want, String got) {
        if (want == null || !want.equals(got))
            errs.add(Diagnostic.error("ai_changed_during_load", rel, rel + " 在加载期间被修改（哈希 " + want + " → " + got + "）", "稍后重试"));
    }
}
