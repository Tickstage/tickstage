package studio.combat.model;

import studio.combat.json.Json;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;

/**
 * Parse -> structural validation (from {@link EncounterSchema}) -> semantic validation -> compile.
 * Every stage collects all problems it can find before failing.
 */
public final class EncounterLoader {
    private final List<Diagnostic> diags = new ArrayList<>();
    private Map<String, Object> root;

    private EncounterLoader() {}

    /** Parse and compile; throws {@link EncounterException} with every diagnostic on failure. */
    public static Encounter load(String json) { return load(json, List.of()); }

    public static Encounter load(String json, List<String> overrides) {
        Result r = check(json, overrides);
        if (r.encounter == null) throw new EncounterException(r.diagnostics);
        return r.encounter;
    }

    public static Encounter fromTree(Object tree) {
        Result r = checkTree(tree);
        if (r.encounter == null) throw new EncounterException(r.diagnostics);
        return r.encounter;
    }

    public record Result(Encounter encounter, List<Diagnostic> diagnostics) {
        public List<Diagnostic> errors() { return diagnostics.stream().filter(Diagnostic::isError).toList(); }
    }

    /** Never throws for bad input: returns diagnostics (errors and warnings) and the encounter if there were no errors. */
    public static Result check(String json, List<String> overrides) { return check(json, overrides, null); }

    /**
     * @param extraInputs optional JSON array text of {@code Input} objects appended to {@code $.inputs}
     *                    (diagnostics then point at their position after the document's own inputs)
     */
    @SuppressWarnings("unchecked")
    public static Result check(String json, List<String> overrides, String extraInputs) {
        Object tree;
        try {
            tree = Json.parse(json);
        } catch (Json.ParseException e) {
            return new Result(null, List.of(Diagnostic.error("json_syntax", "$", e.getMessage(), "fix the JSON syntax at line " + e.line + ", column " + e.column)));
        }
        List<Diagnostic> od = new ArrayList<>();
        for (String o : overrides) {
            try {
                Overrides.apply(tree, o);
            } catch (IllegalArgumentException e) {
                od.add(Diagnostic.error("bad_override", "--set " + o, e.getMessage(), "syntax: path=value, e.g. abilities[id=prism_rain].cooldownTicks=200"));
            }
        }
        if (extraInputs != null) {
            Object extra;
            try {
                extra = Json.parse(extraInputs);
            } catch (Json.ParseException e) {
                return new Result(null, List.of(Diagnostic.error("json_syntax", "--inputs", e.getMessage(), "the inputs file must be a JSON array of inputs")));
            }
            if (!(extra instanceof List<?> l) || !(tree instanceof Map<?, ?> m))
                return new Result(null, List.of(Diagnostic.error("bad_type", "--inputs", "inputs file must be a JSON array", "e.g. [{\"tick\":0,\"kind\":\"move\",...}]")));
            Map<String, Object> root = (Map<String, Object>) m;
            List<Object> merged = new ArrayList<>(root.get("inputs") instanceof List<?> own ? (List<Object>) own : List.of());
            merged.addAll(l);
            root.put("inputs", merged);
        }
        if (!od.isEmpty()) return new Result(null, od);
        return checkTree(tree);
    }

    @SuppressWarnings("unchecked")
    public static Result checkTree(Object tree) {
        EncounterLoader l = new EncounterLoader();
        if (tree instanceof Map<?, ?> m) {
            Object f = m.get("format"), v = m.get("version");
            if (f != null && !EncounterSchema.FORMAT.equals(f))
                return new Result(null, List.of(Diagnostic.error("bad_format", "$.format", "not a studio.encounter document (format=" + f + ")",
                        "set \"format\": \"studio.encounter\"")));
            if (v instanceof Long ver && ver != EncounterSchema.VERSION)
                return new Result(null, List.of(Diagnostic.error("unsupported_version", "$.version", "version " + ver + " is not supported by this reader",
                        "this build reads version " + EncounterSchema.VERSION + "; upgrade studio-combat-core")));
        }
        l.diags.addAll(EncounterSchema.schema().validate(tree));
        if (l.diags.stream().anyMatch(Diagnostic::isError)) return new Result(null, l.diags);
        l.root = (Map<String, Object>) tree;
        Encounter e = l.compile();
        boolean bad = l.diags.stream().anyMatch(Diagnostic::isError);
        return new Result(bad ? null : e, l.diags);
    }

    // ------------------------------------------------------------------ helpers over a validated tree

    private static String s(Map<String, Object> m, String k) { return (String) m.get(k); }
    private static String s(Map<String, Object> m, String k, String d) { Object v = m.get(k); return v == null ? d : (String) v; }
    private static double d(Map<String, Object> m, String k, double def) { Object v = m.get(k); return v == null ? def : ((Number) v).doubleValue(); }
    private static Double dn(Map<String, Object> m, String k) { Object v = m.get(k); return v == null ? null : ((Number) v).doubleValue(); }
    private static int i(Map<String, Object> m, String k, int def) { Object v = m.get(k); return v == null ? def : ((Number) v).intValue(); }
    private static Integer in(Map<String, Object> m, String k) { Object v = m.get(k); return v == null ? null : ((Number) v).intValue(); }
    private static boolean b(Map<String, Object> m, String k, boolean def) { Object v = m.get(k); return v == null ? def : (Boolean) v; }
    @SuppressWarnings("unchecked") private static Map<String, Object> o(Map<String, Object> m, String k) { return (Map<String, Object>) m.get(k); }
    @SuppressWarnings("unchecked") private static List<Object> a(Map<String, Object> m, String k) { Object v = m.get(k); return v == null ? List.of() : (List<Object>) v; }
    @SuppressWarnings("unchecked") private static Map<String, Object> at(List<Object> l, int k) { return (Map<String, Object>) l.get(k); }
    private static List<String> strs(Map<String, Object> m, String k) { List<String> r = new ArrayList<>(); for (Object x : a(m, k)) r.add((String) x); return List.copyOf(r); }

    private void err(String code, String path, String msg, String hint) { diags.add(Diagnostic.error(code, path, msg, hint)); }
    private void warn(String code, String path, String msg, String hint) { diags.add(Diagnostic.warning(code, path, msg, hint)); }

    private Set<String> statusIds = new LinkedHashSet<>(), abilityIds = new LinkedHashSet<>(), templateIds = new LinkedHashSet<>(), actorIds = new LinkedHashSet<>();

    private Set<String> collectIds(String key, String what) {
        Set<String> ids = new LinkedHashSet<>();
        List<Object> l = a(root, key);
        for (int k = 0; k < l.size(); k++) {
            String id = s(at(l, k), "id");
            if (!ids.add(id)) err("duplicate_id", "$." + key + "[" + k + "].id", "duplicate " + what + " id \"" + id + "\"", "ids must be unique within " + key);
        }
        return ids;
    }

    private void ref(Set<String> known, String id, String path, String what) {
        if (id != null && !known.contains(id))
            err("unknown_ref", path, "unknown " + what + " \"" + id + "\"", Schema.suggest(id, new ArrayList<>(known)));
    }

    // ------------------------------------------------------------------ compile

    private Encounter compile() {
        statusIds = collectIds("statuses", "status");
        abilityIds = collectIds("abilities", "ability");
        templateIds = collectIds("templates", "template");
        actorIds = collectIds("actors", "actor");
        for (String t : templateIds) if (actorIds.contains(t)) err("duplicate_id", "$.templates", "template id \"" + t + "\" collides with an actor id", "rename one of them");

        Map<String, Object> ar = o(root, "arena");
        String shape = s(ar, "shape");
        if (shape.equals("circle") && ar.get("radius") == null) err("missing_field", "$.arena.radius", "circle arena needs radius", null);
        if (shape.equals("rect") && (ar.get("width") == null || ar.get("depth") == null)) err("missing_field", "$.arena", "rect arena needs width and depth", null);
        Encounter.Arena arena = new Encounter.Arena(shape, Vec3.of((List<?>) ar.get("center")), d(ar, "radius", 0), d(ar, "width", 0), d(ar, "depth", 0));
        Encounter.Terrain terrain = root.get("terrain") == null ? null : terrain(o(root, "terrain"), arena);
        List<Encounter.Obstacle> walls = new ArrayList<>();
        if (terrain != null) for (Encounter.Obstacle ob : terrain.active(arena.center().y())) if (ob.blocksMove()) walls.add(ob);

        Map<String, Encounter.StatusDef> statuses = new LinkedHashMap<>();
        List<Object> sl = a(root, "statuses");
        for (int k = 0; k < sl.size(); k++) {
            Map<String, Object> m = at(sl, k);
            String p = "$.statuses[" + k + "]";
            Map<String, Object> mo = o(m, "modifiers");
            Encounter.Modifiers mods = mo == null ? Encounter.Modifiers.NONE
                    : new Encounter.Modifiers(d(mo, "damageDealt", 1), d(mo, "damageTaken", 1), d(mo, "healingTaken", 1), d(mo, "moveSpeed", 1));
            List<Effect> onTick = effects(a(m, "onTick"), p + ".onTick", 0);
            if (!onTick.isEmpty() && m.get("tickEveryTicks") == null) err("missing_field", p + ".tickEveryTicks", "onTick needs tickEveryTicks", "e.g. 20 for once per second");
            statuses.putIfAbsent(s(m, "id"), new Encounter.StatusDef(s(m, "id"), s(m, "name", s(m, "id")), i(m, "durationTicks", 1), i(m, "maxStacks", 1),
                    in(m, "tickEveryTicks"), onTick, mods, strs(m, "flags"), s(m, "fx")));
        }

        Map<String, Encounter.AbilityDef> abilities = new LinkedHashMap<>();
        List<Object> al = a(root, "abilities");
        for (int k = 0; k < al.size(); k++) {
            Map<String, Object> m = at(al, k);
            String p = "$.abilities[" + k + "]";
            Encounter.Charge ch = null;
            if (m.get("charge") != null) {
                Map<String, Object> c = o(m, "charge");
                ch = new Encounter.Charge(i(c, "minTicks", 0), i(c, "maxTicks", 1), d(c, "maxScale", 1));
                if (ch.minTicks() > ch.maxTicks()) err("bad_value", p + ".charge.minTicks", "minTicks > maxTicks", "minTicks must be <= maxTicks");
            }
            String target = s(m, "target");
            if ((target.equals("enemy") || target.equals("ally") || target.equals("point")) && m.get("range") == null)
                warn("default_range", p + ".range", "targeted ability without range uses 0 (melee contact)", "set range explicitly");
            Map<String, Double> cost = new TreeMap<>();
            Map<String, Object> cm = o(m, "cost");
            if (cm != null) for (Map.Entry<String, Object> e : cm.entrySet()) cost.put(e.getKey(), ((Number) e.getValue()).doubleValue());
            abilities.putIfAbsent(s(m, "id"), new Encounter.AbilityDef(s(m, "id"), s(m, "name", s(m, "id")), target, d(m, "range", 0),
                    Collections.unmodifiableMap(cost), i(m, "cooldownTicks", 0), i(m, "windupTicks", 0), ch, i(m, "recoveryTicks", 0),
                    b(m, "interruptible", true), b(m, "triggersGcd", true), bindings(o(m, "anim")), bindings(o(m, "fx")),
                    effects(a(m, "effects"), p + ".effects", 0), strs(m, "tags"), b(m, "requiresSight", false)));
        }

        Map<String, Encounter.ActorDef> templates = new LinkedHashMap<>();
        List<Object> tl = a(root, "templates");
        for (int k = 0; k < tl.size(); k++) templates.putIfAbsent(s(at(tl, k), "id"), actor(at(tl, k), "$.templates[" + k + "]", true, arena, abilities));

        List<Encounter.ActorDef> actors = new ArrayList<>();
        Set<String> teams = new LinkedHashSet<>();
        List<Object> acl = a(root, "actors");
        for (int k = 0; k < acl.size(); k++) {
            Encounter.ActorDef ad = actor(at(acl, k), "$.actors[" + k + "]", false, arena, abilities);
            actors.add(ad);
            teams.add(ad.team());
            Encounter.Obstacle in = inside(walls, ad.pos());
            if (in != null) err("inside_obstacle", "$.actors[" + k + "].pos", "spawn position is inside obstacle \"" + in.id() + "\"",
                    "move it out of the box; a body overlapping an obstacle edge is pushed out at spawn");
        }
        if (teams.size() < 2) err("one_team", "$.actors", "all actors are on team " + teams + "; nobody can win", "put opponents on a different team");

        checkSpawnCycles(templates);

        List<Encounter.InputDef> inputs = new ArrayList<>();
        List<Object> il = a(root, "inputs");
        int maxTicks = i(root, "maxTicks", 1);
        for (int k = 0; k < il.size(); k++) inputs.add(input(at(il, k), "$.inputs[" + k + "]", k, maxTicks, actors, abilities));
        for (Encounter.InputDef in : inputs) {
            Vec3 q = in.kind().equals("director") ? ("spawn".equals(in.op()) ? in.pos() : null) : in.kind().equals("pose") || in.kind().equals("move") ? in.point() : null;
            Encounter.Obstacle ob = q == null ? null : inside(walls, q);
            if (ob != null) diags.add(new Diagnostic("warning", "inside_obstacle", "$.inputs[" + in.index() + "]", in.kind() + " position is inside obstacle \"" + ob.id() + "\"",
                    in.kind().equals("pose") ? "this pose will be rejected with obstructed" : "it will be moved to the nearest free point", in.tick(), in.actor()));
        }
        inputs.sort((x, y) -> x.tick() != y.tick() ? Integer.compare(x.tick(), y.tick()) : Integer.compare(x.index(), y.index()));
        checkPoseControl(inputs, actors);

        return new Encounter(s(root, "id"), s(root, "name", s(root, "id")), ((Number) root.get("seed")).longValue(), maxTicks,
                i(root, "decisionIntervalTicks", 4), arena, Collections.unmodifiableMap(statuses), Collections.unmodifiableMap(abilities),
                Collections.unmodifiableMap(templates), List.copyOf(actors), List.copyOf(inputs), root, terrain);
    }

    /** Center strictly inside a move-blocking box (XZ). */
    private static Encounter.Obstacle inside(List<Encounter.Obstacle> walls, Vec3 p) {
        if (p == null) return null;
        for (Encounter.Obstacle o : walls)
            if (p.x() > o.min().x() && p.x() < o.max().x() && p.z() > o.min().z() && p.z() < o.max().z()) return o;
        return null;
    }

    private Encounter.Terrain terrain(Map<String, Object> m, Encounter.Arena arena) {
        List<Object> ol = a(m, "obstacles");
        if (ol.size() > EncounterSchema.MAX_OBSTACLES)
            err("out_of_range", "$.terrain.obstacles", ol.size() + " obstacles, at most " + EncounterSchema.MAX_OBSTACLES, "merge adjacent boxes");
        double floor = arena.center().y();
        Set<String> ids = new LinkedHashSet<>();
        List<Encounter.Obstacle> out = new ArrayList<>();
        for (int k = 0; k < ol.size(); k++) {
            Map<String, Object> o = at(ol, k);
            String p = "$.terrain.obstacles[" + k + "]";
            String id = s(o, "id");
            if (!ids.add(id)) err("duplicate_id", p + ".id", "duplicate obstacle id \"" + id + "\"", "ids must be unique within terrain.obstacles");
            Vec3 min = Vec3.of((List<?>) o.get("min")), max = Vec3.of((List<?>) o.get("max"));
            if (!(min.x() < max.x() && min.y() < max.y() && min.z() < max.z()))
                err("bad_value", p, "obstacle \"" + id + "\" needs min < max on every axis, got " + min + " .. " + max, "swap the corners or give it thickness");
            List<String> blocks = o.get("blocks") == null ? List.of("move", "sight") : strs(o, "blocks");
            if (blocks.isEmpty()) err("too_few", p + ".blocks", "an obstacle must block move, sight or both", "remove the obstacle or omit blocks");
            Encounter.Obstacle ob = new Encounter.Obstacle(id, s(o, "name", id), min, max, blocks.contains("move"), blocks.contains("sight"), s(o, "material"), strs(o, "tags"));
            if (!ob.onLayer(floor))
                warn("off_layer", p, "obstacle \"" + id + "\" spans y " + min.y() + ".." + max.y() + ", outside the walkable layer "
                        + floor + ".." + (floor + Encounter.Terrain.LAYER_HEIGHT) + "; it is kept for renderers and ignored by the simulation", null);
            else {
                double top = ob.top(floor);
                if (ob.blocksMove() && top < 1.25)
                    warn("low_obstacle", p, "obstacle \"" + id + "\" is " + Describe.n(top) + " high; Minecraft bodies step or jump over less than 1.25",
                            "raise it, or drop \"move\" from blocks if players should cross it");
                else if (ob.blocksSight() && top < 1.62)
                    warn("low_obstacle", p, "obstacle \"" + id + "\" is " + Describe.n(top) + " high, below Minecraft eye height 1.62",
                            "raise it, or drop \"sight\" from blocks if it is see-over cover");
            }
            boolean overlaps = arena.circle()
                    ? new Vec3(Math.max(min.x(), Math.min(arena.center().x(), max.x())), 0, Math.max(min.z(), Math.min(arena.center().z(), max.z()))).distXZ(arena.center()) < arena.radius()
                    : max.x() > arena.center().x() - arena.width() / 2 && min.x() < arena.center().x() + arena.width() / 2
                      && max.z() > arena.center().z() - arena.depth() / 2 && min.z() < arena.center().z() + arena.depth() / 2;
            if (!overlaps) warn("outside_arena", p, "obstacle \"" + id + "\" lies outside the arena and never matters", null);
            out.add(ob);
        }
        return new Encounter.Terrain(List.copyOf(out), i(m, "pathBudget", Encounter.Terrain.DEFAULT_PATH_BUDGET));
    }

    private static Map<String, String> bindings(Map<String, Object> m) {
        Map<String, String> r = new LinkedHashMap<>();
        if (m != null) for (Map.Entry<String, Object> e : m.entrySet()) if (!e.getKey().startsWith("x-")) r.put(e.getKey(), (String) e.getValue());
        return Collections.unmodifiableMap(r);
    }

    private Encounter.ActorDef actor(Map<String, Object> m, String p, boolean template, Encounter.Arena arena, Map<String, Encounter.AbilityDef> abilities) {
        String id = s(m, "id");
        List<String> abil = strs(m, "abilities");
        for (int k = 0; k < abil.size(); k++) ref(abilityIds, abil.get(k), p + ".abilities[" + k + "]", "ability");
        Map<String, Encounter.ResourceDef> res = new TreeMap<>();
        Map<String, Object> rm = o(m, "resources");
        if (rm != null) for (Map.Entry<String, Object> e : rm.entrySet()) {
            @SuppressWarnings("unchecked") Map<String, Object> r = (Map<String, Object>) e.getValue();
            double max = d(r, "max", 0), start = d(r, "start", max);
            if (start > max) err("bad_value", p + ".resources." + e.getKey() + ".start", "start " + start + " exceeds max " + max, null);
            res.put(e.getKey(), new Encounter.ResourceDef(max, start, d(r, "regenPerSecond", 0)));
        }
        List<Encounter.PhaseDef> phases = new ArrayList<>();
        List<Object> pl = a(m, "phases");
        Set<String> phaseIds = new LinkedHashSet<>();
        Set<String> allAbil = new LinkedHashSet<>(abil);
        Double prev = null;
        for (int k = 0; k < pl.size(); k++) {
            Map<String, Object> ph = at(pl, k);
            String pp = p + ".phases[" + k + "]";
            if (!phaseIds.add(s(ph, "id"))) err("duplicate_id", pp + ".id", "duplicate phase id \"" + s(ph, "id") + "\"", null);
            Double hb = dn(ph, "hpBelow");
            if (k == 0 && hb != null) err("bad_value", pp + ".hpBelow", "the first phase is the starting phase and cannot have hpBelow", "remove hpBelow");
            if (k > 0 && hb == null) err("missing_field", pp + ".hpBelow", "later phases need an hpBelow threshold", "e.g. 0.5");
            if (k > 1 && hb != null && prev != null && hb >= prev)
                err("bad_value", pp + ".hpBelow", "hpBelow must decrease phase by phase (" + hb + " >= " + prev + ")", "use a value < " + prev);
            if (hb != null) prev = hb;
            List<String> pa = ph.get("abilities") == null ? null : strs(ph, "abilities");
            if (pa != null) for (int j = 0; j < pa.size(); j++) { ref(abilityIds, pa.get(j), pp + ".abilities[" + j + "]", "ability"); allAbil.add(pa.get(j)); }
            phases.add(new Encounter.PhaseDef(s(ph, "id"), s(ph, "name", s(ph, "id")), hb, i(ph, "transitionTicks", 0), pa,
                    effects(a(ph, "onEnter"), pp + ".onEnter", 0), s(ph, "anim"), s(ph, "fx")));
        }
        for (String ab : allAbil) {
            Encounter.AbilityDef ad = abilities.get(ab);
            if (ad == null) continue;
            for (String r : ad.cost().keySet())
                if (!res.containsKey(r)) err("missing_resource", p + ".resources", "ability \"" + ab + "\" costs \"" + r + "\" but " + (id) + " has no such resource",
                        "add resources." + r + " or remove the cost");
        }
        Encounter.BrainDef brain = Encounter.BrainDef.DEFAULT;
        if (m.get("brain") != null) brain = brain(o(m, "brain"), p + ".brain", allAbil, phaseIds);
        Vec3 pos = null;
        if (!template) {
            pos = Vec3.of((List<?>) m.get("pos"));
            double rad = d(m, "radius", 0.5);
            if (!arena.contains(pos, 0)) err("outside_arena", p + ".pos", "spawn position is outside the arena", "move it inside the arena bounds");
            else pos = arena.clamp(pos, rad);
        }
        return new Encounter.ActorDef(id, s(m, "name", id), s(m, "team"), s(m, "role"), s(m, "model"), pos, d(m, "yaw", 0), s(m, "control", "auto"),
                List.copyOf(phases), d(m, "hp", 1), Collections.unmodifiableMap(res), d(m, "moveSpeed", 4), d(m, "radius", 0.5), i(m, "gcdTicks", 10),
                d(m, "threatMult", 1), abil, brain, in(m, "lifetimeTicks"), template, strs(m, "tags"));
    }

    private Encounter.BrainDef brain(Map<String, Object> m, String p, Set<String> known, Set<String> phaseIds) {
        List<Encounter.RuleDef> rules = new ArrayList<>();
        List<Object> rl = a(m, "rules");
        Set<String> selectors = new HashSet<>(List.of(EncounterSchema.TARGET_SELECTORS));
        for (int k = 0; k < rl.size(); k++) {
            Map<String, Object> r = at(rl, k);
            String rp = p + ".rules[" + k + "]";
            String ab = s(r, "ability");
            if (!known.contains(ab)) err("unknown_ref", rp + ".ability", "rule uses ability \"" + ab + "\" the actor does not know",
                    abilityIds.contains(ab) ? "add it to the actor's abilities" : Schema.suggest(ab, new ArrayList<>(known)));
            String tgt = s(r, "target", "focus");
            if (!selectors.contains(tgt) && !(tgt.startsWith("role:") && tgt.length() > 5))
                err("bad_enum", rp + ".target", "unknown target selector \"" + tgt + "\"", Schema.suggest(tgt, List.of(EncounterSchema.TARGET_SELECTORS)));
            Encounter.Condition c = Encounter.Condition.ALWAYS;
            if (r.get("when") != null) {
                Map<String, Object> w = o(r, "when");
                String wp = rp + ".when";
                for (String sk : new String[]{"targetLacksStatus", "selfLacksStatus", "selfHasStatus"}) ref(statusIds, s(w, sk), wp + "." + sk, "status");
                if (w.get("phase") != null) ref(phaseIds, s(w, "phase"), wp + ".phase", "phase");
                Map<String, Double> ra = null;
                if (w.get("resourceAbove") != null) {
                    ra = new TreeMap<>();
                    for (Map.Entry<String, Object> e : o(w, "resourceAbove").entrySet()) ra.put(e.getKey(), ((Number) e.getValue()).doubleValue());
                }
                double[] ab2 = w.get("alliesBelow") == null ? null : new double[]{d(o(w, "alliesBelow"), "hp", 0), d(o(w, "alliesBelow"), "count", 1)};
                double[] en = w.get("enemiesNear") == null ? null : new double[]{d(o(w, "enemiesNear"), "radius", 0), d(o(w, "enemiesNear"), "count", 1)};
                c = new Encounter.Condition(dn(w, "selfHpBelow"), dn(w, "selfHpAbove"), dn(w, "targetHpBelow"), dn(w, "targetHpAbove"),
                        (Boolean) w.get("targetCasting"), s(w, "targetLacksStatus"), s(w, "selfLacksStatus"), s(w, "selfHasStatus"), ab2, en,
                        s(w, "phase"), in(w, "summonsBelow"), ra, dn(w, "chance"), in(w, "afterTick"));
            }
            rules.add(new Encounter.RuleDef(ab, tgt, c, s(r, "note")));
        }
        double rmin = d(m, "rangeMin", 0), rmax = d(m, "rangeMax", 2.5);
        if (rmin > rmax) err("bad_value", p + ".rangeMin", "rangeMin " + rmin + " > rangeMax " + rmax, null);
        return new Encounter.BrainDef(s(m, "policy", "standard"), s(m, "focus", "nearest"), rmin, rmax, b(m, "dodge", true),
                i(m, "reactionTicks", 6), i(m, "reactionJitterTicks", 4), d(m, "spread", 0), List.copyOf(rules));
    }

    private static final int MAX_DEPTH = 12;

    private List<Effect> effects(List<Object> l, String p, int depth) {
        List<Effect> out = new ArrayList<>();
        if (depth > MAX_DEPTH) { err("too_deep", p, "effects nested deeper than " + MAX_DEPTH, "flatten the effect tree"); return out; }
        for (int k = 0; k < l.size(); k++) {
            Effect e = effect(at(l, k), p + "[" + k + "]", depth);
            if (e != null) out.add(e);
        }
        return List.copyOf(out);
    }

    private Effect effect(Map<String, Object> m, String p, int depth) {
        boolean onCaster = "caster".equals(s(m, "on", "target"));
        return switch (s(m, "type")) {
            case "damage" -> new Effect.Damage(d(m, "amount", 0), d(m, "variance", 0), onCaster, s(m, "fx"));
            case "heal" -> new Effect.Heal(d(m, "amount", 0), d(m, "variance", 0), onCaster, s(m, "fx"));
            case "shield" -> new Effect.Shield(d(m, "amount", 0), i(m, "durationTicks", 1), onCaster, s(m, "fx"));
            case "status" -> { ref(statusIds, s(m, "status"), p + ".status", "status");
                yield new Effect.ApplyStatus(s(m, "status"), i(m, "stacks", 1), in(m, "durationTicks"), onCaster, s(m, "fx")); }
            case "cleanse" -> { ref(statusIds, s(m, "status"), p + ".status", "status"); yield new Effect.Cleanse(s(m, "status"), onCaster); }
            case "area" -> {
                String shape = s(m, "shape");
                double radius = d(m, "radius", -1), inner = d(m, "innerRadius", 0), width = d(m, "width", -1), length = d(m, "length", -1);
                switch (shape) {
                    case "circle", "sector" -> { if (radius < 0) err("missing_field", p + ".radius", shape + " area needs radius", null); }
                    case "ring" -> {
                        if (radius < 0) err("missing_field", p + ".radius", "ring area needs radius (outer)", null);
                        else if (inner >= radius) err("bad_value", p + ".innerRadius", "innerRadius must be < radius", null);
                    }
                    case "rect" -> { if (width < 0 || length < 0) err("missing_field", p, "rect area needs width and length", null); }
                    default -> {}
                }
                yield new Effect.Area(shape, s(m, "at", "target"), Math.max(radius, 0), inner, d(m, "angleDeg", 90), Math.max(width, 0), Math.max(length, 0),
                        i(m, "warnTicks", 0), s(m, "affects", "enemies"), in(m, "maxTargets"), s(m, "fx"), effects(a(m, "effects"), p + ".effects", depth + 1),
                        b(m, "cover", false));
            }
            case "delay" -> new Effect.Delay(i(m, "ticks", 1), effects(a(m, "effects"), p + ".effects", depth + 1));
            case "repeat" -> new Effect.Repeat(i(m, "count", 1), i(m, "everyTicks", 1), effects(a(m, "effects"), p + ".effects", depth + 1));
            case "projectile" -> new Effect.Projectile(d(m, "speed", 1), s(m, "fx"), effects(a(m, "effects"), p + ".effects", depth + 1), b(m, "cover", false));
            case "spawn" -> { ref(templateIds, s(m, "template"), p + ".template", "template");
                yield new Effect.Spawn(s(m, "template"), i(m, "count", 1), d(m, "spread", 1.5), s(m, "at", "caster"), in(m, "lifetimeTicks")); }
            case "move" -> new Effect.Move("caster".equals(s(m, "who", "caster")), "toward".equals(s(m, "mode")), d(m, "distance", 0), i(m, "ticks", 4), s(m, "fx"));
            case "interrupt" -> new Effect.Interrupt(i(m, "lockoutTicks", 0), s(m, "fx"));
            case "resource" -> new Effect.Resource(s(m, "resource"), d(m, "amount", 0), onCaster);
            case "threat" -> new Effect.Threat(d(m, "amount", 0), onCaster);
            case "cue" -> new Effect.Cue(s(m, "fx"), s(m, "anim"), onCaster);
            default -> null;
        };
    }

    /** A template whose abilities spawn itself (directly or transitively) would grow without bound. */
    private void checkSpawnCycles(Map<String, Encounter.ActorDef> templates) {
        Map<String, Set<String>> edges = new TreeMap<>();
        for (Encounter.ActorDef t : templates.values()) {
            Set<String> out = new LinkedHashSet<>();
            for (String ab : t.abilities()) {
                List<Object> al = a(root, "abilities");
                for (Object o : al) {
                    @SuppressWarnings("unchecked") Map<String, Object> am = (Map<String, Object>) o;
                    if (ab.equals(am.get("id"))) collectSpawns(a(am, "effects"), out);
                }
            }
            edges.put(t.id(), out);
        }
        for (String start : edges.keySet()) {
            if (reaches(edges, start, start, new HashSet<>()))
                err("spawn_cycle", "$.templates", "template \"" + start + "\" can (transitively) spawn itself", "break the cycle; summons may not summon their own template");
        }
    }

    private static boolean reaches(Map<String, Set<String>> edges, String from, String goal, Set<String> seen) {
        for (String n : edges.getOrDefault(from, Set.of())) {
            if (n.equals(goal)) return true;
            if (seen.add(n) && reaches(edges, n, goal, seen)) return true;
        }
        return false;
    }

    @SuppressWarnings("unchecked")
    private static void collectSpawns(List<Object> effects, Set<String> out) {
        for (Object o : effects) {
            Map<String, Object> m = (Map<String, Object>) o;
            if ("spawn".equals(m.get("type"))) out.add((String) m.get("template"));
            collectSpawns(a(m, "effects"), out);
        }
    }

    /**
     * Poses come in every tick, so they get one {@code not_controllable} warning per actor, and only when the actor is
     * still auto at that tick: director control switches count from the next tick on, because poses run before inputs.
     */
    private void checkPoseControl(List<Encounter.InputDef> inputs, List<Encounter.ActorDef> actors) {
        Map<String, String> control = new HashMap<>(), next = new HashMap<>();
        for (Encounter.ActorDef ad : actors) control.put(ad.id(), ad.control());
        Set<String> warned = new HashSet<>();
        int at = Integer.MIN_VALUE;
        for (Encounter.InputDef in : inputs) {
            if (in.tick() != at) { control.putAll(next); next.clear(); at = in.tick(); }
            if ("director".equals(in.kind()) && "control".equals(in.op()) && in.actor() != null && in.control() != null) next.put(in.actor(), in.control());
            if ("pose".equals(in.kind()) && "auto".equals(control.get(in.actor())) && warned.add(in.actor()))
                diags.add(new Diagnostic("warning", "not_controllable", "$.inputs[" + in.index() + "].actor", "actor \"" + in.actor()
                        + "\" is auto at tick " + in.tick() + "; its poses until a director control switch will be rejected at runtime",
                        "set control to \"scripted\" or \"mixed\", or switch it with a director control input on an earlier tick", in.tick(), in.actor()));
        }
    }

    private Encounter.InputDef input(Map<String, Object> m, String p, int index, int maxTicks, List<Encounter.ActorDef> actors, Map<String, Encounter.AbilityDef> abilities) {
        int tick = i(m, "tick", 0);
        String kind = s(m, "kind"), actor = s(m, "actor");
        if (tick >= maxTicks) diags.add(new Diagnostic("warning", "input_after_end", p + ".tick", "input at tick " + tick + " is after maxTicks " + maxTicks + " and never applies", "remove it or raise maxTicks", tick, actor));
        java.util.function.BiConsumer<String, String> need = (field, why) -> {
            if (m.get(field) == null) diags.add(new Diagnostic("error", "missing_field", p + "." + field, kind + " input needs \"" + field + "\"", why, tick, actor));
        };
        Vec3 point = m.get("point") == null ? null : Vec3.of((List<?>) m.get("point"));
        Vec3 pos = m.get("pos") == null ? null : Vec3.of((List<?>) m.get("pos"));
        if (!kind.equals("director")) {
            need.accept("actor", "name the actor this input drives");
            if (actor != null && !actorIds.contains(actor) && !actor.contains("."))
                diags.add(new Diagnostic("error", "unknown_ref", p + ".actor", "unknown actor \"" + actor + "\"", Schema.suggest(actor, new ArrayList<>(actorIds)), tick, actor));
            if (actor != null && !kind.equals("pose")) for (Encounter.ActorDef ad : actors)
                if (ad.id().equals(actor) && ad.control().equals("auto"))
                    diags.add(new Diagnostic("warning", "not_controllable", p + ".actor", "actor \"" + actor + "\" has control=auto; its inputs will be rejected at runtime",
                            "set control to \"scripted\" or \"mixed\" (or switch it with a director control input)", tick, actor));
            if (kind.equals("cast")) {
                need.accept("ability", "which ability to cast");
                String ab = s(m, "ability");
                if (ab != null) {
                    ref(abilityIds, ab, p + ".ability", "ability");
                    Encounter.AbilityDef ad = abilities.get(ab);
                    if (ad != null && ad.target().equals("point") && point == null) need.accept("point", "point-target ability");
                    if (ad != null && (ad.target().equals("enemy") || ad.target().equals("ally")) && m.get("target") == null) need.accept("target", ad.target() + "-target ability");
                }
            }
            if (kind.equals("external_damage")) {
                need.accept("target", "name the opposing actor");
                need.accept("amount", "positive base damage");
            }
            if (kind.equals("move")) need.accept("point", "move destination");
            if (kind.equals("pose")) { need.accept("point", "authoritative position"); need.accept("yaw", "authoritative facing, degrees"); }
        } else {
            need.accept("op", "director operation: phase | spawn | cue | control");
            String op = s(m, "op");
            if ("phase".equals(op)) { need.accept("actor", "actor to switch"); need.accept("phase", "phase id to enter"); }
            if ("spawn".equals(op)) { need.accept("template", "template to spawn"); need.accept("pos", "spawn position"); ref(templateIds, s(m, "template"), p + ".template", "template"); }
            if ("control".equals(op)) { need.accept("actor", "actor to switch"); need.accept("control", "auto | scripted | mixed"); }
            if (actor != null && !actorIds.contains(actor)) ref(actorIds, actor, p + ".actor", "actor");
        }
        return new Encounter.InputDef(index, tick, kind, actor, s(m, "ability"), s(m, "target"), point, s(m, "op"), s(m, "phase"), s(m, "template"),
                pos, s(m, "team"), s(m, "control"), s(m, "fx"), s(m, "note"), m.get("yaw") == null ? null : ((Number) m.get("yaw")).doubleValue(), s(m, "face"),
                m.get("amount") instanceof Number amount ? amount.doubleValue() : null);
    }
}
