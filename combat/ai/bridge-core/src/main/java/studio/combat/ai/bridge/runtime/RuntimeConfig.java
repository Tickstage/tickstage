package studio.combat.ai.bridge.runtime;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import studio.combat.ai.api.Limits;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.json.JsonException;
import studio.combat.ai.json.SchemaValidator;
import studio.combat.ai.team.TeamCoordinator;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;
import studio.combat.model.Diagnostic;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.sim.Rng;

/**
 * {@code studio.combat.ai.runtime} v1：把 combat-ai 档案绑定到 combat/core 遭遇里的角色、动态召唤模板与 Boss 阶段。
 * 所有路径相对配置文件所在目录解析（禁止绝对路径），整个目录可以原样移交。
 * 加载即校验：任何错误都以 {@link Diagnostic} 列出，调用方据此给出结构化失败与退出码 1。
 */
public final class RuntimeConfig {
    public static final String FORMAT = "studio.combat.ai.runtime";
    public static final String CORE = "core";
    /** --set 的特殊主体：{@code projection.<开关>=true|false}，改宿主投影（见 {@link Projection}）。 */
    public static final String PROJECTION = "projection";

    /** 一份已读取的档案。json 只读共享；每次运行各自 {@link AgentProfile#fromJson} 出新实例。 */
    public record ProfileRef(String path, Map<String, Object> json, String hash) {
        public String profileId() { return J.str(json, "id", "?"); }
    }

    /**
     * 角色或召唤模板的绑定。phases 的键为阶段 id，"*" 为未单列阶段的默认；值为 null 表示该阶段明确交给 core 策略。
     */
    public record Binding(String subject, String kind, Map<String, ProfileRef> phases, boolean obeyForcedTarget, String source) {
        public boolean anyAi() { return phases.values().stream().anyMatch(p -> p != null); }

        public ProfileRef profileFor(String phase) {
            if (phase != null && phases.containsKey(phase)) return phases.get(phase);
            return phases.get("*");
        }

        public Map<String, Object> toJson() {
            Map<String, Object> ph = new LinkedHashMap<>();
            phases.forEach((k, v) -> ph.put(k, v == null ? CORE : v.path()));
            return J.map("kind", kind, "source", source, "phases", ph, "forcedTarget", obeyForcedTarget ? "obey" : "ignore");
        }
    }

    public record TeamSpec(String team, Map<String, Object> coordinator, Integer infoDelayTicks, String path) {
        public TeamCoordinator build() { return TeamCoordinator.fromJson(coordinator); }
    }

    public final Path file;
    public final Map<String, Object> raw;
    public final String id;
    public final String encounterPath;
    public final Encounter encounter;
    public final String encounterHash;
    public final long seed;
    public final Limits limits;
    public final String defaultPolicy;
    public final Map<String, Binding> actors;
    public final Map<String, Binding> templates;
    public final Map<String, TeamSpec> teams;
    public final Projection projection;
    public final List<Diagnostic> warnings;
    public final String fingerprint;
    private final String configHash;
    private final Map<String, String> profileHashes;

    private RuntimeConfig(Path file, Map<String, Object> raw, String id, String encounterPath, Encounter encounter,
                          String encounterHash, long seed, Limits limits, String defaultPolicy, Map<String, Binding> actors,
                          Map<String, Binding> templates, Map<String, TeamSpec> teams, Projection projection, List<Diagnostic> warnings,
                          String configHash, Map<String, String> profileHashes) {
        this.file = file;
        this.raw = raw;
        this.id = id;
        this.encounterPath = encounterPath;
        this.encounter = encounter;
        this.encounterHash = encounterHash;
        this.seed = seed;
        this.limits = limits;
        this.defaultPolicy = defaultPolicy;
        this.actors = actors;
        this.templates = templates;
        this.teams = teams;
        this.projection = projection;
        this.warnings = warnings;
        this.configHash = configHash;
        this.profileHashes = profileHashes;
        long h = 0xcbf29ce484222325L;
        h = mix(h, configHash);
        h = mix(h, encounterHash);
        for (var e : profileHashes.entrySet()) h = mix(mix(h, e.getKey()), e.getValue());
        this.fingerprint = String.format("%016x", h);
    }

    private static long mix(long h, String s) { return (h ^ Rng.fnv(s)) * 0x100000001b3L; }

    public static String hash(String text) { return String.format("%016x", Rng.fnv(text)); }

    /** 配置、遭遇、各档案的内容指纹：explain/whatif 用它拒绝不匹配的输入。 */
    public Map<String, Object> fingerprintJson() {
        return J.map("combined", fingerprint, "config", configHash, "encounter", encounterHash,
                "encounterId", encounter.id(), "profiles", new TreeMap<>(profileHashes));
    }

    public Map<String, Object> bindingsJson() {
        Map<String, Object> a = new LinkedHashMap<>();
        actors.forEach((k, v) -> a.put(k, v.toJson()));
        Map<String, Object> t = new LinkedHashMap<>();
        templates.forEach((k, v) -> t.put(k, v.toJson()));
        Map<String, Object> tm = new LinkedHashMap<>();
        teams.forEach((k, v) -> tm.put(k, J.map("coordinator", v.path() == null ? "inline" : v.path(),
                "infoDelayTicks", v.infoDelayTicks() == null ? "auto" : v.infoDelayTicks())));
        return J.map("actors", a, "templates", t, "teams", tm, "defaultPolicy", defaultPolicy == null ? "none" : defaultPolicy,
                "projection", projection.toJson());
    }

    /** 加载失败时携带全部诊断。 */
    public static final class Invalid extends Exception {
        public final List<Diagnostic> errors, warnings;

        Invalid(List<Diagnostic> errors, List<Diagnostic> warnings) {
            super(errors.isEmpty() ? "invalid" : errors.get(0).message());
            this.errors = List.copyOf(errors);
            this.warnings = List.copyOf(warnings);
        }
    }

    // ------------------------------------------------------------------ overrides

    /**
     * 一条参数覆盖：{@code <主体>[@阶段].<路径>=<JSON 值>}。主体是 actors/templates 里的 id，或 {@code team:<队伍>}。
     * 路径按「.」分段；遇到数组时，段名匹配元素的 id 字段，或写下标。
     */
    public record Patch(String subject, String phase, List<String> path, Object value, String text) {
        public static Patch parse(String s) {
            int eq = s.indexOf('=');
            if (eq <= 0) throw new IllegalArgumentException("--set 需要 主体.路径=值，得到 \"" + s + "\"");
            String lhs = s.substring(0, eq), rhs = s.substring(eq + 1);
            Object v;
            try { v = Json.parse(rhs); } catch (RuntimeException e) { v = rhs; }
            String subj;
            String rest;
            if (lhs.startsWith("team:")) {
                int dot = lhs.indexOf('.');
                if (dot < 0) throw new IllegalArgumentException("--set " + lhs + " 缺少路径");
                subj = lhs.substring(0, dot);
                rest = lhs.substring(dot + 1);
            } else {
                int dot = lhs.indexOf('.');
                if (dot <= 0) throw new IllegalArgumentException("--set " + lhs + " 缺少路径（形如 mender.options.mend.weight=2）");
                subj = lhs.substring(0, dot);
                rest = lhs.substring(dot + 1);
            }
            String phase = null;
            int at = subj.indexOf('@');
            if (at > 0) { phase = subj.substring(at + 1); subj = subj.substring(0, at); }
            return new Patch(subj, phase, List.of(rest.split("\\.")), v, s);
        }

        public boolean touchesPerception() { return !path.isEmpty() && (path.get(0).equals("perception") || path.get(0).equals("skillLevel")); }
    }

    // ------------------------------------------------------------------ loading

    public static RuntimeConfig load(Path file) throws IOException, Invalid { return load(file, List.of()); }

    public static RuntimeConfig load(Path file, List<Patch> patches) throws IOException, Invalid {
        List<Diagnostic> errs = new ArrayList<>(), warns = new ArrayList<>();
        String text = Files.readString(file, StandardCharsets.UTF_8);
        Map<String, Object> raw;
        try {
            raw = J.obj(Json.parse(text), "config");
        } catch (JsonException e) {
            throw new Invalid(List.of(Diagnostic.error("config_parse", "$", file + ": " + e.getMessage(), "fix the JSON syntax")), List.of());
        }
        Path base = file.toAbsolutePath().getParent();
        if (!FORMAT.equals(raw.get("format")))
            errs.add(Diagnostic.error("config_format", "$.format", "format must be \"" + FORMAT + "\", got " + raw.get("format"),
                    "is this a profile or an encounter instead of a runtime config?"));
        if (!Double.valueOf(1).equals(raw.get("version")))
            errs.add(Diagnostic.error("config_version", "$.version", "version must be 1", null));
        if (!errs.isEmpty()) throw new Invalid(errs, warns);
        unknownKeys(raw, "$", Set.of("format", "version", "id", "description", "encounter", "seed", "limits", "defaultPolicy",
                "teams", "actors", "templates", "projection"), errs);

        // encounter
        Map<String, Object> encSpec = raw.get("encounter") instanceof String s ? J.map("path", s) : J.objOr(raw, "encounter");
        String encPath = (String) encSpec.get("path");
        Encounter enc = null;
        String encHash = "";
        if (encPath == null) errs.add(Diagnostic.error("missing_encounter", "$.encounter.path", "encounter path is required", null));
        else {
            Path ef = resolve(base, encPath, "$.encounter.path", errs);
            if (ef != null) {
                try {
                    String et = Files.readString(ef, StandardCharsets.UTF_8);
                    encHash = hash(et);
                    EncounterLoader.Result r = EncounterLoader.check(et, List.of());
                    for (Diagnostic d : r.diagnostics()) (d.isError() ? errs : warns).add(withPath(d, "encounter:" + encPath));
                    enc = r.encounter();
                } catch (NoSuchFileException e) {
                    errs.add(Diagnostic.error("missing_file", "$.encounter.path", "encounter file not found: " + encPath, "paths are relative to " + base));
                }
            }
            if (enc != null && encSpec.get("id") != null && !enc.id().equals(encSpec.get("id")))
                errs.add(Diagnostic.error("encounter_mismatch", "$.encounter.id", "config expects encounter \"" + encSpec.get("id")
                        + "\" but " + encPath + " is \"" + enc.id() + "\"", "point the config at the right encounter or fix encounter.id"));
        }
        if (enc == null) throw new Invalid(errs, warns);

        Limits limits;
        try { limits = Limits.fromJson(J.objOr(raw, "limits")); } catch (JsonException e) {
            errs.add(Diagnostic.error("bad_limits", "$.limits", e.getMessage(), null));
            limits = Limits.DEFAULT;
        }
        long seed = raw.get("seed") instanceof Number n ? n.longValue() : enc.seed();
        String def = (String) raw.get("defaultPolicy");
        if (def != null && !def.equals(CORE))
            errs.add(Diagnostic.error("bad_default_policy", "$.defaultPolicy", "defaultPolicy must be \"core\" or absent", null));

        Map<String, Object> actorSpecs = J.objOr(raw, "actors"), templateSpecs = J.objOr(raw, "templates");
        Map<String, Object> teamSpecs = J.objOr(raw, "teams");
        Map<String, Map<String, Object>> patched = new TreeMap<>();
        Map<String, ProfileRef> cache = new LinkedHashMap<>();

        Map<String, Binding> actors = new LinkedHashMap<>();
        Map<String, Binding> templates = new LinkedHashMap<>();
        Map<String, Encounter.ActorDef> actorDefs = new LinkedHashMap<>();
        for (Encounter.ActorDef a : enc.actors()) actorDefs.put(a.id(), a);
        for (String k : actorSpecs.keySet())
            if (!actorDefs.containsKey(k))
                errs.add(Diagnostic.error("unknown_actor", "$.actors." + k, "encounter " + enc.id() + " has no actor \"" + k + "\"",
                        studio.combat.model.Schema.suggest(k, new ArrayList<>(actorDefs.keySet()))));
        for (String k : templateSpecs.keySet())
            if (!enc.templates().containsKey(k))
                errs.add(Diagnostic.error("unknown_template", "$.templates." + k, "encounter " + enc.id() + " has no template \"" + k + "\"",
                        studio.combat.model.Schema.suggest(k, new ArrayList<>(enc.templates().keySet()))));
        Object projSpec = raw.get("projection");
        for (Patch p : patches)
            if (p.subject().equals(PROJECTION)) {
                Map<String, Object> pm = projSpec instanceof String s0 ? J.map("preset", s0)
                        : projSpec instanceof Map<?, ?> ? J.obj(J.deepCopy(projSpec), "projection") : new LinkedHashMap<>();
                applyPatch(pm, p, errs);
                projSpec = pm;
            }
        Projection projection = Projection.parse(projSpec, errs);
        for (Patch p : patches) {
            if (p.subject().equals(PROJECTION)) continue;
            boolean known = p.subject().startsWith("team:") ? teamSpecs.containsKey(p.subject().substring(5))
                    : actorSpecs.containsKey(p.subject()) || templateSpecs.containsKey(p.subject());
            if (!known) errs.add(Diagnostic.error("bad_override", p.text(), "--set subject \"" + p.subject() + "\" is not bound in the config",
                    "subjects: " + new TreeSet<>(actorSpecs.keySet()) + " " + new TreeSet<>(templateSpecs.keySet())));
        }

        for (Encounter.ActorDef a : enc.actors()) {
            Binding b = binding(a.id(), "actor", actorSpecs.get(a.id()), a, def, base, patches, cache, errs, warns);
            if (b != null) actors.put(a.id(), b);
        }
        for (Encounter.ActorDef t : enc.templates().values()) {
            Binding b = binding(t.id(), "template", templateSpecs.get(t.id()), t, def, base, patches, cache, errs, warns);
            if (b != null) templates.put(t.id(), b);
        }

        // 同一档案 id 却是不同内容：多半是拿错了同名档案
        Map<String, ProfileRef> used = new LinkedHashMap<>();
        for (Binding b : actors.values()) for (ProfileRef p : b.phases().values()) if (p != null) used.putIfAbsent(p.path(), p);
        for (Binding b : templates.values()) for (ProfileRef p : b.phases().values()) if (p != null) used.putIfAbsent(p.path(), p);
        Map<String, ProfileRef> byId = new TreeMap<>();
        for (ProfileRef p : used.values()) {
            ProfileRef prev = byId.putIfAbsent(p.profileId(), p);
            // --set 产生的副本（path+set）与原文件同源，不算冲突
            if (prev != null && !prev.hash().equals(p.hash()) && !sourceOf(prev.path()).equals(sourceOf(p.path())))
                errs.add(Diagnostic.error("profile_id_conflict", p.path(), "profile id \"" + p.profileId() + "\" is used by two different files: "
                        + prev.path() + " and " + p.path(), "give each profile a distinct id"));
        }

        Map<String, TeamSpec> teams = new LinkedHashMap<>();
        Set<String> teamNames = new LinkedHashSet<>();
        for (Encounter.ActorDef a : enc.actors()) teamNames.add(a.team());
        for (var e : teamSpecs.entrySet()) {
            String at = "$.teams." + e.getKey();
            if (!teamNames.contains(e.getKey()))
                warns.add(Diagnostic.warning("unknown_team", at, "no initial actor is on team \"" + e.getKey() + "\"", "teams: " + teamNames));
            Map<String, Object> ts;
            try { ts = J.obj(e.getValue(), at); } catch (JsonException x) { errs.add(Diagnostic.error("bad_team", at, x.getMessage(), null)); continue; }
            unknownKeys(ts, at, Set.of("coordinator", "infoDelayTicks"), errs);
            Object c = ts.get("coordinator");
            Map<String, Object> cj = null;
            String cpath = null;
            try {
                if (c instanceof String s) {
                    cpath = s;
                    Path f = resolve(base, s, at + ".coordinator", errs);
                    if (f != null) cj = J.obj(Json.read(f), s);
                } else if (c != null) cj = J.obj(J.deepCopy(c), at + ".coordinator");
                else cj = Map.of();
            } catch (NoSuchFileException x) {
                errs.add(Diagnostic.error("missing_file", at + ".coordinator", "coordinator file not found: " + cpath, null));
            } catch (JsonException x) {
                errs.add(Diagnostic.error("bad_team", at + ".coordinator", x.getMessage(), null));
            }
            if (cj == null) continue;
            for (Patch p : patches)
                if (p.subject().equals("team:" + e.getKey())) {
                    cj = J.obj(J.deepCopy(cj), "team");
                    applyPatch(cj, p, errs);
                }
            try { TeamCoordinator.fromJson(cj); } catch (RuntimeException x) {
                errs.add(Diagnostic.error("bad_team", at + ".coordinator", x.getMessage(), null));
                continue;
            }
            Object rawDelay = ts.get("infoDelayTicks");
            Integer delay = rawDelay instanceof Number n ? n.intValue() : null;
            if (rawDelay != null && (delay == null || delay != ((Number) rawDelay).doubleValue() || delay < 0
                    || delay > studio.combat.ai.perception.PerceptionConfig.MAX_REACTION_DELAY)) {
                errs.add(Diagnostic.error("bad_team", at + ".infoDelayTicks", "infoDelayTicks 必须是 0.."
                        + studio.combat.ai.perception.PerceptionConfig.MAX_REACTION_DELAY + " 的整数，得到 " + Json.writeCompact(rawDelay), null));
                continue;
            }
            teams.put(e.getKey(), new TeamSpec(e.getKey(), cj, delay, cpath));
            if (cpath != null) patched.put(cpath, cj);
        }

        // 档案依赖的职责必须由本队协调器提供，否则 duty 条件永远不成立
        Map<String, Set<String>> provided = new TreeMap<>();
        teams.forEach((k, v) -> {
            Set<String> s = new TreeSet<>();
            for (Object o : J.arrOr(v.coordinator(), "duties")) s.add(String.valueOf(J.obj(o, "duty").get("duty")));
            provided.put(k, s);
        });
        for (Binding b : actors.values()) {
            String team = actorDefs.get(b.subject()).team();
            for (ProfileRef p : new LinkedHashSet<>(b.phases().values())) {
                if (p == null) continue;
                for (String d : dutiesUsed(p.json()))
                    if (!provided.getOrDefault(team, Set.of()).contains(d))
                        warns.add(Diagnostic.warning("duty_unassigned", "$.actors." + b.subject(), "profile " + p.path() + " checks duty \""
                                + d + "\" but team \"" + team + "\" has no coordinator rule for it", "add it under teams." + team + ".coordinator.duties"));
            }
        }

        if (!errs.isEmpty()) throw new Invalid(errs, warns);
        Map<String, String> ph = new TreeMap<>();
        for (ProfileRef p : used.values()) ph.put(p.path(), p.hash());
        patched.forEach((k, v) -> ph.put("team:" + k, hash(Json.writeCompact(v))));
        String cfgHash = hash(text + (patches.isEmpty() ? "" : "|set:" + patches.stream().map(Patch::text).toList()));
        return new RuntimeConfig(file, raw, J.str(raw, "id", file.getFileName().toString()), encPath, enc, encHash, seed, limits, def,
                actors, templates, teams, projection, warns, cfgHash, ph);
    }

    private static Binding binding(String id, String kind, Object spec, Encounter.ActorDef def, String defaultPolicy, Path base,
                                   List<Patch> patches, Map<String, ProfileRef> cache, List<Diagnostic> errs, List<Diagnostic> warns) {
        String at = "$." + kind + "s." + id;
        if (spec == null) {
            if (defaultPolicy == null) {
                errs.add(Diagnostic.error("unbound_" + kind, at, kind + " \"" + id + "\" has no binding",
                        "bind a profile, write {\"policy\":\"core\"}, or set \"defaultPolicy\":\"core\""));
                return null;
            }
            Map<String, ProfileRef> core = new LinkedHashMap<>();
            core.put("*", null);
            return new Binding(id, kind, core, true, "defaultPolicy");
        }
        Map<String, Object> s;
        try { s = J.obj(spec, at); } catch (JsonException e) { errs.add(Diagnostic.error("bad_binding", at, e.getMessage(), null)); return null; }
        unknownKeys(s, at, Set.of("policy", "profile", "phases", "forcedTarget", "allowRoleMismatch", "note"), errs);
        String policy = (String) s.get("policy");
        boolean obey = !"ignore".equals(s.get("forcedTarget"));
        if (s.get("forcedTarget") != null && !List.of("obey", "ignore").contains(s.get("forcedTarget")))
            errs.add(Diagnostic.error("bad_binding", at + ".forcedTarget", "forcedTarget must be obey or ignore", null));
        boolean allowRole = Boolean.TRUE.equals(s.get("allowRoleMismatch"));
        Map<String, ProfileRef> phases = new LinkedHashMap<>();
        if (CORE.equals(policy)) {
            if (s.containsKey("profile") || s.containsKey("phases"))
                errs.add(Diagnostic.error("bad_binding", at, "policy \"core\" cannot also name profiles", "drop profile/phases or the policy"));
            phases.put("*", null);
            return new Binding(id, kind, phases, obey, "explicit");
        }
        if (policy != null && !policy.equals("ai")) {
            errs.add(Diagnostic.error("bad_binding", at + ".policy", "policy must be \"ai\" or \"core\"", null));
            return null;
        }
        List<String> phaseIds = new ArrayList<>();
        for (Encounter.PhaseDef p : def.phases()) phaseIds.add(p.id());
        if (s.get("profile") instanceof String p) phases.put("*", ref(p, base, at + ".profile", cache, errs));
        Map<String, Object> ps = J.objOr(s, "phases");
        for (var e : ps.entrySet()) {
            if (!phaseIds.contains(e.getKey())) {
                errs.add(Diagnostic.error("unknown_phase", at + ".phases." + e.getKey(), id + " has no phase \"" + e.getKey() + "\"",
                        "phases: " + phaseIds));
                continue;
            }
            if (CORE.equals(e.getValue())) phases.put(e.getKey(), null);
            else if (e.getValue() instanceof String p) phases.put(e.getKey(), ref(p, base, at + ".phases." + e.getKey(), cache, errs));
            else errs.add(Diagnostic.error("bad_binding", at + ".phases." + e.getKey(), "phase binding must be a profile path or \"core\"", null));
        }
        if (phases.isEmpty()) {
            errs.add(Diagnostic.error("bad_binding", at, "binding needs \"profile\", \"phases\" or \"policy\":\"core\"", null));
            return null;
        }
        if (!phases.containsKey("*")) {
            for (String p : phaseIds) if (!phases.containsKey(p))
                errs.add(Diagnostic.error("unbound_phase", at + ".phases", "phase \"" + p + "\" of " + id + " has no profile",
                        "add a default \"profile\" or bind the phase (use \"core\" to keep the built-in policy)"));
            if (phaseIds.isEmpty()) errs.add(Diagnostic.error("bad_binding", at, id + " has no phases; use \"profile\"", null));
        }
        // 参数覆盖作用在档案副本上，再做静态检查
        for (var e : new ArrayList<>(phases.entrySet())) {
            ProfileRef r = e.getValue();
            if (r == null) continue;
            Map<String, Object> json = r.json();
            boolean touched = false;
            for (Patch p : patches) {
                if (!p.subject().equals(id) || (p.phase() != null && !p.phase().equals(e.getKey()))) continue;
                if (!touched) { json = J.obj(J.deepCopy(json), "profile"); touched = true; }
                applyPatch(json, p, errs);
            }
            if (touched) {
                r = new ProfileRef(r.path() + (e.getKey().equals("*") ? "" : "@" + e.getKey()) + "+set", json, hash(Json.writeCompact(json)));
                cache.put(r.path(), r);
                e.setValue(r);
            }
            checkProfile(id, def, e.getKey(), r, allowRole, at, errs, warns);
        }
        if ("scripted".equals(def.control()))
            warns.add(Diagnostic.warning("scripted_actor", at, id + " has control=scripted: core never asks a policy, the AI binding will not run",
                    "bind it with {\"policy\":\"core\"} or change its control mode"));
        return new Binding(id, kind, phases, obey, "explicit");
    }

    private static String sourceOf(String path) {
        int k = path.indexOf("+set");
        String s = k < 0 ? path : path.substring(0, k);
        int at = s.lastIndexOf('@');
        return at > s.lastIndexOf('/') && at > 0 ? s.substring(0, at) : s;
    }

    private static ProfileRef ref(String p, Path base, String at, Map<String, ProfileRef> cache, List<Diagnostic> errs) {
        ProfileRef c = cache.get(p);
        if (c != null) return c;
        Path f = resolve(base, p, at, errs);
        if (f == null) return null;
        try {
            String text = Files.readString(f, StandardCharsets.UTF_8);
            Map<String, Object> json = J.obj(Json.parse(text), p);
            ProfileRef r = new ProfileRef(p, json, hash(text));
            cache.put(p, r);
            return r;
        } catch (NoSuchFileException e) {
            errs.add(Diagnostic.error("missing_file", at, "profile not found: " + p, "paths are relative to " + base));
        } catch (IOException | JsonException e) {
            errs.add(Diagnostic.error("profile_parse", at, p + ": " + e.getMessage(), null));
        }
        return null;
    }

    private static void checkProfile(String id, Encounter.ActorDef def, String phase, ProfileRef r, boolean allowRole, String at,
                                     List<Diagnostic> errs, List<Diagnostic> warns) {
        if (r == null) return;
        String where = at + (phase.equals("*") ? ".profile" : ".phases." + phase);
        List<String> schema = SchemaValidator.validate(r.json(), "profile");
        for (String s : schema) errs.add(Diagnostic.error("profile_schema", where, r.path() + ": " + s, null));
        if (!schema.isEmpty()) return;
        try {
            AgentProfile.fromJson(r.json(), Registry.withBuiltins());
        } catch (RuntimeException e) {
            errs.add(Diagnostic.error("profile_invalid", where, r.path() + ": " + e.getMessage(), null));
            return;
        }
        String role = J.str(r.json(), "role", "");
        if (!role.isEmpty() && def.role() != null && !role.equals(def.role()) && !allowRole)
            errs.add(Diagnostic.error("profile_role_mismatch", where, r.path() + " is written for role \"" + role + "\" but " + id
                    + " has role \"" + def.role() + "\"", "bind the right profile, or set \"allowRoleMismatch\":true on purpose"));
        Set<String> usable = new TreeSet<>();
        if (phase.equals("*")) {
            usable.addAll(def.abilities());
            for (Encounter.PhaseDef p : def.phases()) if (p.abilities() != null) usable.addAll(p.abilities());
        } else {
            for (Encounter.PhaseDef p : def.phases())
                if (p.id().equals(phase)) usable.addAll(p.abilities() != null ? p.abilities() : def.abilities());
        }
        Set<String> missing = new TreeSet<>();
        for (Object o : J.arrOr(r.json(), "options")) {
            Map<?, ?> act = (Map<?, ?>) ((Map<?, ?>) o).get("action");
            Object sk = act == null ? null : act.get("skill");
            if (sk instanceof String s && !usable.contains(s)) missing.add(s);
        }
        if (!missing.isEmpty())
            errs.add(Diagnostic.error("profile_skill_unavailable", where, r.path() + " casts " + missing + " which " + id
                    + (phase.equals("*") ? "" : " in phase " + phase) + " cannot use", "usable: " + usable));
    }

    static Set<String> dutiesUsed(Map<String, Object> profile) {
        Set<String> out = new TreeSet<>();
        for (Object o : J.arrOr(profile, "options"))
            for (Object c : J.arrOr(J.obj(o, "option"), "conditions")) {
                if (!(c instanceof Map<?, ?> m)) continue;
                if (m.get("duty") instanceof String d) out.add(d);
                if (m.get("fact") instanceof String f && f.startsWith("self.duty.")) out.add(f.substring(10));
            }
        return out;
    }

    @SuppressWarnings("unchecked")
    static void applyPatch(Map<String, Object> root, Patch p, List<Diagnostic> errs) {
        Object cur = root;
        List<String> path = p.path();
        for (int i = 0; i < path.size(); i++) {
            String seg = path.get(i);
            boolean last = i == path.size() - 1;
            if (cur instanceof Map<?, ?> m) {
                Map<String, Object> mm = (Map<String, Object>) m;
                if (last) { mm.put(seg, p.value()); return; }
                Object next = mm.get(seg);
                if (next == null) { next = new LinkedHashMap<String, Object>(); mm.put(seg, next); }
                cur = next;
            } else if (cur instanceof List<?> l) {
                List<Object> ll = (List<Object>) l;
                int idx = -1;
                for (int k = 0; k < ll.size(); k++)
                    if (ll.get(k) instanceof Map<?, ?> e && seg.equals(e.get("id"))) idx = k;
                if (idx < 0 && seg.matches("\\d+")) idx = Integer.parseInt(seg);
                if (idx < 0 || idx >= ll.size()) {
                    List<Object> ids = new ArrayList<>();
                    for (Object e : ll) if (e instanceof Map<?, ?> em) ids.add(em.get("id"));
                    errs.add(Diagnostic.error("bad_override", p.text(), "no element \"" + seg + "\" in " + String.join(".", path.subList(0, i)),
                            "ids: " + ids));
                    return;
                }
                if (last) { ll.set(idx, p.value()); return; }
                cur = ll.get(idx);
            } else {
                errs.add(Diagnostic.error("bad_override", p.text(), "cannot descend into " + String.join(".", path.subList(0, i)), null));
                return;
            }
        }
    }

    private static Path resolve(Path base, String p, String at, List<Diagnostic> errs) {
        Path q = Path.of(p);
        if (q.isAbsolute()) {
            errs.add(Diagnostic.error("absolute_path", at, "absolute path \"" + p + "\" is not portable",
                    "write it relative to the config file (" + base + ")"));
            return null;
        }
        return base.resolve(q).normalize();
    }

    private static void unknownKeys(Map<String, Object> m, String at, Set<String> known, List<Diagnostic> errs) {
        for (String k : m.keySet())
            if (!known.contains(k))
                errs.add(Diagnostic.error("unknown_key", at + "." + k, "unknown key \"" + k + "\"",
                        studio.combat.model.Schema.suggest(k, new ArrayList<>(known))));
    }

    private static Diagnostic withPath(Diagnostic d, String prefix) {
        return new Diagnostic(d.severity(), d.code(), prefix + (d.path() == null ? "" : " " + d.path()), d.message(), d.hint(), d.tick(), d.actor());
    }
}
