package studio.fx.player.bukkit;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.function.Function;
import studio.fx.player.format.Issue;
import studio.fx.player.format.Op;
import studio.fx.player.format.Playback;
import studio.fx.player.format.PlaybackParser;

/**
 * 从目录加载 *.fxp.json。每个文件独立校验：格式/生命周期（PlaybackParser）→ 版本匹配 →
 * 资源包哈希匹配 → 服务器能力（粒子数据类型、原版声音键）。任何一步失败该特效都不会被加载。
 */
final class EffectRegistry {
    record LoadProblem(String file, List<Issue> issues) {}

    record Settings(String serverVersion, boolean allowVersionMismatch, String packSha1, boolean enforcePackMatch) {}

    /** 服务器侧能力查询，便于测试替换。返回 null 表示通过，否则返回错误说明。 */
    interface ServerCheck {
        String particle(String key, Class<?> expectedData);

        String sound(String key);
    }

    private final Map<String, Playback> effects;
    private final List<LoadProblem> problems;
    private final List<String> warnings;

    private EffectRegistry(Map<String, Playback> effects, List<LoadProblem> problems, List<String> warnings) {
        this.effects = Collections.unmodifiableMap(effects);
        this.problems = List.copyOf(problems);
        this.warnings = List.copyOf(warnings);
    }

    Map<String, Playback> effects() { return effects; }
    List<LoadProblem> problems() { return problems; }
    List<String> warnings() { return warnings; }

    static EffectRegistry load(Path dir, Settings settings, ServerCheck check, Function<Op.Particle, Class<?>> expected) {
        Map<String, Playback> effects = new TreeMap<>();
        List<LoadProblem> problems = new ArrayList<>();
        List<String> warnings = new ArrayList<>();
        List<Path> files = new ArrayList<>();
        try {
            Files.createDirectories(dir);
            try (DirectoryStream<Path> ds = Files.newDirectoryStream(dir, "*.fxp.json")) {
                ds.forEach(files::add);
            }
        } catch (IOException e) {
            problems.add(new LoadProblem(dir.toString(), List.of(new Issue("io", "", e.toString()))));
        }
        Collections.sort(files);
        if (settings.packSha1().isEmpty()) {
            warnings.add("未配置 resource-pack.sha1，无法核对播放文件与服务器资源包是否匹配");
        }
        for (Path f : files) {
            String name = f.getFileName().toString();
            String text;
            try {
                if (Files.size(f) > PlaybackParser.MAX_INPUT_BYTES) {
                    problems.add(new LoadProblem(name, List.of(new Issue("input_too_large", "", "超过 16 MiB"))));
                    continue;
                }
                text = Files.readString(f, StandardCharsets.UTF_8);
            } catch (IOException e) {
                problems.add(new LoadProblem(name, List.of(new Issue("io", "", e.toString()))));
                continue;
            }
            PlaybackParser.Result r = PlaybackParser.parse(text);
            if (!r.ok()) {
                problems.add(new LoadProblem(name, r.errors()));
                continue;
            }
            Playback pb = r.playback();
            List<Issue> issues = new ArrayList<>();
            if (!pb.minecraft().equals(settings.serverVersion()) && !settings.allowVersionMismatch()) {
                issues.add(new Issue("version_mismatch", "/target/minecraft",
                    "播放文件目标 " + pb.minecraft() + "，服务器为 " + settings.serverVersion()));
            }
            if (!settings.packSha1().isEmpty() && !settings.packSha1().equalsIgnoreCase(pb.packSha1())) {
                Issue i = new Issue("version_mismatch", "/resourcePack/sha1",
                    "播放文件对应资源包 " + pb.packSha1() + "，服务器配置为 " + settings.packSha1());
                if (settings.enforcePackMatch()) {
                    issues.add(i);
                } else {
                    warnings.add(name + ": " + i);
                }
            }
            pb.timeline().forEach((tick, ops) -> {
                for (int j = 0; j < ops.size(); j++) {
                    Op op = ops.get(j);
                    String where = "/timeline@tick=" + tick + "/ops/" + j;
                    if (op instanceof Op.Particle p) {
                        String e = check.particle(p.particle(), expected.apply(p));
                        if (e != null) {
                            issues.add(new Issue("unsupported_particle", where, e));
                        }
                    } else if (op instanceof Op.Sound s) {
                        String e = check.sound(s.sound());
                        if (e != null) {
                            issues.add(new Issue("unknown_reference", where, e));
                        }
                    }
                }
            });
            if (effects.containsKey(pb.id())) {
                issues.add(new Issue("duplicate_id", "/effect/id", "特效 id `" + pb.id() + "` 已由其他文件加载"));
            }
            if (!issues.isEmpty()) {
                problems.add(new LoadProblem(name, dedupe(issues)));
                continue;
            }
            for (Issue w : r.warnings()) {
                warnings.add(name + ": " + w);
            }
            effects.put(pb.id(), pb);
        }
        return new EffectRegistry(effects, problems, warnings);
    }

    private static List<Issue> dedupe(List<Issue> issues) {
        Map<String, Issue> m = new TreeMap<>();
        for (Issue i : issues) {
            m.putIfAbsent(i.code() + "|" + i.message(), i);
        }
        return new ArrayList<>(m.values());
    }
}
