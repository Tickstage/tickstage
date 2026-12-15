package studio.combat.paper.engine;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * 场景查找：内置（jar 内 {@code scenarios/}，构建时取自 examples/combat）、数据目录 {@code encounters/*.json}、
 * 配置里列出的额外文件。名字冲突时用户文件优先，便于覆盖内置场景。每次开局都重新读文件，修改后无需重载。
 */
public final class Scenarios {
    public static final List<String> BUILTIN = List.of("prism-choir", "bramble-gate");

    private final Path encountersDir;
    private final List<Path> extraFiles;
    private final ClassLoader loader;

    public Scenarios(Path encountersDir, List<Path> extraFiles, ClassLoader loader) {
        this.encountersDir = encountersDir;
        this.extraFiles = List.copyOf(extraFiles);
        this.loader = loader;
    }

    /** 名字 → 来源描述，按内置、目录、额外文件的顺序。 */
    public Map<String, String> list() {
        Map<String, String> m = new LinkedHashMap<>();
        for (String b : BUILTIN) m.put(b, "builtin:" + b);
        if (encountersDir != null && Files.isDirectory(encountersDir)) {
            List<Path> files = new ArrayList<>();
            try (DirectoryStream<Path> ds = Files.newDirectoryStream(encountersDir, "*.json")) {
                for (Path p : ds) files.add(p);
            } catch (IOException ignored) {
                // 目录不可读时只列内置
            }
            files.sort(null);
            for (Path p : files) m.put(baseName(p), p.toString());
        }
        for (Path p : extraFiles) m.put(baseName(p), p.toString());
        return m;
    }

    public ScenarioSource resolve(String name) throws IOException {
        String origin = list().get(name);
        if (origin == null) throw new IllegalArgumentException("未知场景 \"" + name + "\"，可用：" + String.join(", ", list().keySet()));
        if (origin.startsWith("builtin:")) {
            try (InputStream in = loader.getResourceAsStream("scenarios/" + name + ".encounter.json")) {
                if (in == null) throw new IOException("jar 内缺少 scenarios/" + name + ".encounter.json");
                return new ScenarioSource(name, origin, new String(in.readAllBytes(), StandardCharsets.UTF_8));
            }
        }
        return new ScenarioSource(name, origin, Files.readString(Path.of(origin), StandardCharsets.UTF_8));
    }

    static String baseName(Path p) {
        String f = p.getFileName().toString();
        String lower = f.toLowerCase(Locale.ROOT);
        if (lower.endsWith(".encounter.json")) return f.substring(0, f.length() - ".encounter.json".length());
        if (lower.endsWith(".json")) return f.substring(0, f.length() - ".json".length());
        return f;
    }
}
