package studio.combat.paper.bukkit;

import net.kyori.adventure.text.serializer.legacy.LegacyComponentSerializer;
import org.bukkit.Bukkit;
import org.bukkit.Color;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.NamespacedKey;
import org.bukkit.Particle;
import org.bukkit.SoundCategory;
import org.bukkit.World;
import org.bukkit.block.data.BlockData;
import org.bukkit.entity.BlockDisplay;
import org.bukkit.entity.Display;
import org.bukkit.entity.Entity;
import org.bukkit.entity.EntitySnapshot;
import org.bukkit.entity.TextDisplay;
import org.bukkit.entity.Interaction;
import org.bukkit.boss.BarColor;
import org.bukkit.boss.BarStyle;
import org.bukkit.boss.BossBar;
import org.bukkit.entity.Player;
import studio.combat.paper.engine.LiveRules;
import studio.combat.paper.engine.FxSink;
import studio.combat.sim.ActorView;
import org.bukkit.event.entity.CreatureSpawnEvent;
import org.bukkit.persistence.PersistentDataType;
import org.bukkit.plugin.Plugin;
import org.joml.Matrix4f;
import studio.combat.paper.engine.ActorFrame;
import studio.combat.paper.engine.ActorLook;
import studio.combat.json.JsonWriter;
import studio.combat.paper.engine.ActorModels;
import studio.combat.paper.engine.ActorPack;
import studio.combat.paper.engine.ActorPerf;
import studio.combat.paper.engine.BlockLookPath;
import studio.combat.paper.engine.PlateVisibility;
import studio.combat.paper.engine.Stage;

import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;
import java.util.logging.Logger;

/**
 * 用展示实体（BlockDisplay×3 + TextDisplay×1）表现一个角色，预警/投射物/反馈只用粒子与声音。
 * 所有实体 {@code setPersistent(false)}，并打上 {@code studio_combat} 与 {@code studio_combat:<局>} 标签、PDC 局 id，
 * 只在角色首次出现时创建，之后每 tick 移动和变形。场地所在区块在本局期间持有插件区块票据，回收时释放。
 * 本类不改方块、不碰其他实体。
 *
 * <p>角色包（可选）：{@code plugins/StudioCombat/actor-pack/actors.json} 存在时，按 model id / role 映射到的角色改用
 * 骨架部件（每部件一个 ItemDisplay + 名牌，记账见 {@link ActorModels}，实体见 {@link ItemDisplayParts}）；未映射、骨架损坏或超出
 * {@code maxEntitiesPerSession} 时回退原方块外观并告警一次。目录不存在时行为与之前完全相同。
 *
 * <p>分项计时见 {@link ActorPerf}：每 tick 只累加，局回收（{@link #dispose}）时输出一行 {@code [actor-perf]}。
 * 方块外观实体经 {@link BlockLookPath} 生成：默认用实体快照带 {@code block_state}，不创建 Bukkit BlockData；
 * JVM 参数 {@code -D}{@value #BLOCK_LOOK_PROP}{@code =blockdata} 强制旧路径（实机对照用）。
 */
final class DisplayStage implements Stage {
    static final String TAG = "studio_combat";
    static final String BLOCK_LOOK_PROP = "studio.combat.blockLook";

    private final ChunkTickets chunkTickets;
    private final World world;
    private final String sessionId, sessionTag;
    private final NamespacedKey key, actorKey;
    private final LiveRules live;
    private final ActorPack pack;
    private final Map<String, Interaction> interactions = new LinkedHashMap<>();
    private final Map<String, BossBar> bars = new LinkedHashMap<>();
    private final Logger log;
    private final ActorPerf perf = new ActorPerf();
    private final Consumer<String> warn;
    private final List<long[]> tickets = new ArrayList<>();
    private final Map<String, Visual> actors = new LinkedHashMap<>();
    private final ActorModels models;
    private final BlockLookPath<Location, EntitySnapshot, BlockData, BlockDisplay> blockLooks;
    private long created;
    private int createdThisTick, particlesThisTick, lost;
    private boolean disposed;
    /** 名牌登记（按观察者隐藏，见 {@link PlateVisibility}）；plateOwner 是正在生成/补建名牌的角色。 */
    private PlateVisibility<TextDisplay> plates;
    private String plateOwner;

    private static final class Visual {
        ActorLook look;
        BlockDisplay body, head, accent;
        TextDisplay plate;
        String poseKey, label;
        int glow = Integer.MIN_VALUE;
        int respawns;
        boolean gone;

        List<Entity> all() {
            List<Entity> l = new ArrayList<>(4);
            if (body != null) l.add(body);
            if (head != null) l.add(head);
            if (accent != null) l.add(accent);
            if (plate != null) l.add(plate);
            return l;
        }
    }

    DisplayStage(Plugin plugin, ChunkTickets chunkTickets, World world, String sessionId, double minX, double minZ, double maxX, double maxZ,
                 Consumer<String> warn, LiveRules live, ActorPack projectPack) {
        long c0 = System.nanoTime();
        this.chunkTickets = chunkTickets;
        this.world = world;
        this.sessionId = sessionId;
        this.sessionTag = TAG + ":" + sessionId;
        this.key = new NamespacedKey(plugin, "session");
        this.actorKey = new NamespacedKey(plugin, "actor");
        this.live = live;
        this.warn = warn;
        this.log = plugin.getLogger();
        Path packDir = plugin.getDataFolder().toPath().resolve("actor-pack");
        long p0 = System.nanoTime();
        ActorPack.Loaded loaded = projectPack == null ? ActorPack.loadCached(packDir) : new ActorPack.Loaded(projectPack, false);
        long packNs = System.nanoTime() - p0;
        this.pack = loaded.pack();
        if (pack != null && loaded.fresh()) {
            warn.accept("[actor-pack] 已加载 " + pack.entries().size() + " 个角色骨架（" + packDir + "），资源包 sha1 " + pack.packSha1()
                    + (pack.mergedSha1().isEmpty() ? "" : "（合并包 sha1 " + pack.mergedSha1() + "）")
                    + "；客户端未加载该资源包时部件显示为缺失模型");
            for (String p : pack.problems()) warn.accept("[actor-pack] " + p);
        }
        this.models = pack == null ? null : new ActorModels(pack, (rig, init, f, interp) -> {
            Location loc = new Location(world, f.x(), f.y(), f.z(), f.yaw(), 0);
            long t0 = System.nanoTime();
            TextDisplay plate = plate(loc.clone().add(0, rig.restHeight() + 0.4, 0));
            long t1 = perf.add(ActorPerf.Phase.PLATE_INIT, t0);
            ItemDisplayParts parts = new ItemDisplayParts(world, rig, init, loc, interp, this::tag, plate);
            perf.add(ActorPerf.Phase.PARTS_INIT, t1);
            return parts;
        }, warn, sessionId, perf);
        this.blockLooks = new BlockLookPath<>(BlockLookPath.Mode.parse(System.getProperty(BLOCK_LOOK_PROP)), new BlockLookPath.Backend<Location, EntitySnapshot, BlockData, BlockDisplay>() {
            @Override public String blockKey(String material) {
                Material m = Material.matchMaterial(material);
                return (m != null && m.isBlock() ? m : Material.STONE).getKey().toString();
            }

            @Override public EntitySnapshot snapshot(String snbt) { return Bukkit.getEntityFactory().createEntitySnapshot(snbt); }

            @Override public BlockDisplay fromSnapshot(EntitySnapshot s, Location at) {
                BlockDisplay d = (BlockDisplay) s.createEntity(world);
                configure(d);
                d.spawnAt(at, CreatureSpawnEvent.SpawnReason.CUSTOM);
                return d;
            }

            @Override public BlockData blockData(String key) { return Material.matchMaterial(key).createBlockData(); }

            @Override public BlockDisplay fromBlockData(BlockData data, Location at) {
                return world.spawn(at, BlockDisplay.class, d -> {
                    d.setBlock(data);
                    configure(d);
                });
            }
        }, perf, warn, sessionId);
        try {
            for (int cx = ((int) Math.floor(minX)) >> 4; cx <= ((int) Math.floor(maxX)) >> 4; cx++) {
                for (int cz = ((int) Math.floor(minZ)) >> 4; cz <= ((int) Math.floor(maxZ)) >> 4; cz++) {
                    chunkTickets.acquire(world, cx, cz);
                    tickets.add(new long[]{cx, cz});
                }
            }
        } catch (RuntimeException ex) {
            releaseTickets();
            throw ex;
        }
        perf.outsideRender(System.nanoTime() - c0, packNs, loaded.fresh());
    }

    @Override public int chunkTickets() { return tickets.size(); }
    @Override public FxSink.Pose bone(String actor, String name) { return models == null ? null : models.bone(actor, name); }
    @Override public int liveInteractions() { return interactions.size(); }
    @Override public int activeBossBars() { return bars.size(); }

    boolean owns(String actor, Entity entity) { return entity.equals(interactions.get(actor)); }

    @Override public void syncLive(ActorView actor, ActorFrame f, boolean controlled) {
        if (live == null || disposed) return;
        String id = actor.id(), def = actor.def().id();
        if (!f.alive() || controlled || live.slots().containsKey(id)) {
            removeLive(id);
            return;
        }
        Location loc = new Location(world, f.x(), f.y(), f.z(), f.yaw(), 0);
        Interaction hit = interactions.get(id);
        if (hit == null || !hit.isValid()) {
            LiveRules.Hitbox box = live.hitboxes().get(def);
            ActorPack.Entry model = pack.resolve(actor.def().model(), actor.role());
            double height = model == null ? ActorLook.of(actor).height() : model.rig().restHeight();
            Interaction proxy = world.spawn(loc, Interaction.class, entity -> {
                tag(entity);
                entity.getPersistentDataContainer().set(actorKey, PersistentDataType.STRING, id);
                entity.setInteractionWidth((float) (box == null ? Math.max(1, actor.radius() * 2) : box.width()));
                entity.setInteractionHeight((float) (box == null ? height : box.height()));
                entity.setResponsive(true);
            });
            interactions.put(id, proxy);
            created++;
            createdThisTick++;
        } else move(hit, loc);
        LiveRules.Bar spec = live.bars().get(def);
        if (spec != null && spec.enabled()) {
            BossBar bar = bars.computeIfAbsent(id, k -> Bukkit.createBossBar(spec.title() == null ? id : spec.title(),
                    BarColor.valueOf(spec.color()), BarStyle.valueOf(spec.style())));
            bar.setProgress(Math.clamp(f.hpFrac(), 0, 1));
            for (Player p : world.getPlayers()) {
                boolean visible = p.getLocation().distanceSquared(loc) <= spec.range() * spec.range();
                if (visible && !bar.getPlayers().contains(p)) bar.addPlayer(p);
            }
            for (Player p : bar.getPlayers())
                if (p.getWorld() != world || p.getLocation().distanceSquared(loc) > spec.range() * spec.range()) bar.removePlayer(p);
        }
    }

    private void removeLive(String id) {
        Interaction hit = interactions.remove(id);
        if (hit != null) hit.remove();
        BossBar bar = bars.remove(id);
        if (bar != null) bar.removeAll();
    }

    @Override
    public void beginTick() {
        if (!disposed) perf.beginTick(entitiesCreatedThisTick(), particlesThisTick);
        createdThisTick = 0;
        particlesThisTick = 0;
        if (models != null) models.beginTick();
    }

    // ------------------------------------------------------------------ actors

    @Override
    public void spawnActor(String id, ActorLook look, ActorFrame f) {
        if (disposed) return;
        plateOwner = id;
        long t0 = System.nanoTime();
        if (models != null && models.spawn(id, look, f)) {
            perf.add(ActorPerf.Phase.MODEL_SPAWN, t0);
            return;
        }
        Visual v = new Visual();
        v.look = look;
        build(v, f);
        actors.put(id, v);
        long t1 = System.nanoTime();
        apply(v, f);
        perf.add(ActorPerf.Phase.BLOCK_FIRST_APPLY, t1);
        perf.spawned(id, perf.add(ActorPerf.Phase.BLOCK_SPAWN, t0) - t0, v.all().size(), false);
    }

    private void build(Visual v, ActorFrame f) {
        Location loc = new Location(world, f.x(), f.y(), f.z(), f.yaw(), 0);
        v.body = block(loc, v.look.body());
        v.head = v.look.summon() ? null : block(loc, v.look.head());
        v.accent = block(loc, v.look.accent());
        long t0 = System.nanoTime();
        v.plate = plate(loc.clone().add(0, plateY(v.look), 0));
        perf.add(ActorPerf.Phase.BLOCK_PLATE, t0);
        created += v.all().size();
        createdThisTick += v.all().size();
        v.poseKey = null;
        v.label = null;
        v.glow = Integer.MIN_VALUE;
    }

    private TextDisplay plate(Location at) {
        TextDisplay plate = world.spawn(at, TextDisplay.class, t -> {
            tag(t);
            t.setBillboard(Display.Billboard.CENTER);
            t.setLineWidth(240);
            t.setShadowed(true);
            t.setBackgroundColor(Color.fromARGB(96, 0, 0, 0));
            t.setTeleportDuration(2);
        });
        if (plates != null) plates.bound(plateOwner, plate);
        return plate;
    }

    private BlockDisplay block(Location loc, String material) {
        return blockLooks.spawn(material, loc);
    }

    /** 入世界前的配置（两条路径相同）。 */
    private void configure(BlockDisplay d) {
        tag(d);
        d.setTeleportDuration(2);
        d.setInterpolationDuration(3);
        d.setShadowRadius(0.4f);
        d.setShadowStrength(0.6f);
    }

    private void tag(Entity e) {
        e.setPersistent(false);
        e.addScoreboardTag(TAG);
        e.addScoreboardTag(sessionTag);
        e.getPersistentDataContainer().set(key, PersistentDataType.STRING, sessionId);
        if (plateOwner != null) e.getPersistentDataContainer().set(actorKey, PersistentDataType.STRING, plateOwner);
        e.setSilent(true);
    }

    private static double plateY(ActorLook l) { return l.height() + (l.summon() ? 0.3 : 0.55); }

    @Override
    public void updateActor(String id, ActorFrame f) {
        plateOwner = id;
        long t0 = System.nanoTime();
        if (models != null && models.update(id, f)) {
            perf.add(ActorPerf.Phase.MODEL_UPDATE, t0);
            return;
        }
        Visual v = actors.get(id);
        if (v == null || disposed || v.gone) return;
        updateBlock(id, v, f);
        perf.add(ActorPerf.Phase.BLOCK_UPDATE, t0);
    }

    private void updateBlock(String id, Visual v, ActorFrame f) {
        boolean broken = false;
        for (Entity e : v.all()) if (!e.isValid()) broken = true;
        if (broken) {
            // 区块卸载或被别的插件移除：只补建一次，避免每 tick 反复创建
            for (Entity e : v.all()) if (e.isValid()) e.remove();
            if (v.respawns++ >= 1) {
                v.gone = true;
                lost++;
                warn.accept("[" + sessionId + "] 角色 " + id + " 的展示实体再次失效，停止补建（status 中计入 lostVisuals）");
                return;
            }
            build(v, f);
        }
        apply(v, f);
    }

    private void apply(Visual v, ActorFrame f) {
        Location loc = new Location(world, f.x(), f.y(), f.z(), f.yaw(), 0);
        for (Entity e : new Entity[]{v.body, v.head, v.accent}) if (e != null) move(e, loc);
        move(v.plate, loc.clone().add(0, plateY(v.look) - (f.alive() ? 0 : v.look.height() * 0.6), 0));
        String pk = f.action() + "|" + Math.round(f.progress() * 10) + "|" + f.alive() + "|" + f.bodyHidden() + "|"
                + (f.action().equals("move") || f.action().equals("stunned") || f.action().equals("charge") ? f.tick() / 3 : 0);
        if (!pk.equals(v.poseKey)) {
            v.poseKey = pk;
            pose(v, f);
        }
        if (!f.label().equals(v.label)) {
            v.label = f.label();
            v.plate.text(LegacyComponentSerializer.legacySection().deserialize(f.label()));
        }
        int g = f.alive() ? f.glowRgb() : -1;
        if (g != v.glow) {
            v.glow = g;
            for (Display d : new Display[]{v.body, v.head})
                if (d != null) {
                    d.setGlowing(g >= 0);
                    if (g >= 0) d.setGlowColorOverride(Color.fromRGB(g & 0xFFFFFF));
                }
        }
    }

    private static void move(Entity e, Location loc) {
        Location cur = e.getLocation();
        if (cur.getWorld() == loc.getWorld() && cur.distanceSquared(loc) < 1e-6 && Math.abs(cur.getYaw() - loc.getYaw()) < 0.05f) return;
        e.teleport(loc);
    }

    /** 动作 → 整体倾斜/抬升 + 法器位置。局部坐标 +Z 为角色前方，原点为脚底。 */
    private void pose(Visual v, ActorFrame f) {
        ActorLook l = v.look;
        double w = l.width(), h = l.height();
        float pitch = 0, roll = 0, lift = 0;
        double accY = h * 0.35, accZ = w * 0.25, accX = w * 0.62, accS = w * 0.38, spin = 0;
        int phase = f.tick() / 3;
        switch (f.alive() ? f.action() : "dead") {
            case "move" -> { pitch = 6; lift = (phase % 2 == 0) ? 0.05f : 0f; }
            case "cast" -> { pitch = -12; accY = h + 0.25; accX = 0; accZ = 0; }
            case "charge" -> {
                pitch = -8;
                accY = h + 0.3;
                accX = 0;
                accZ = 0;
                accS = w * 0.38 * (1 + 0.8 * Math.max(0, f.progress()));
                spin = phase * 25;
            }
            case "release" -> { pitch = 22; accY = h * 0.5; accZ = w * 1.3; accX = 0; }
            case "recover" -> pitch = 4;
            case "stunned" -> { roll = (phase % 2 == 0) ? 14 : -14; accY = h * 0.15; }
            case "transition" -> { lift = 0.6f; accY = h + 0.6; accX = 0; accZ = 0; accS = w * 0.6; spin = phase * 40; }
            case "dead" -> { pitch = 90; accS = 0; }
            default -> {}
        }
        if (l.summon()) lift += 0.5f + ((phase % 4 < 2) ? 0.08f : 0f);
        float hide = f.bodyHidden() ? 0f : 1f;
        double bodyH = l.summon() ? w : h * 0.58, headS = w * 0.72;
        part(v.body, lift, pitch, roll, 0, 0, 0, w * hide, bodyH * hide, w * 0.7 * hide, 0);
        if (v.head != null) part(v.head, lift, pitch, roll, 0, bodyH, 0, headS * hide, headS * hide, headS * hide, 0);
        part(v.accent, lift, pitch, roll, accX, accY, accZ, accS * hide, accS * hide, accS * hide, spin);
    }

    /** 以块中心 (cx, cy底, cz) 放置尺寸 (sx, sy, sz) 的方块，绕脚底整体倾斜。 */
    private static void part(BlockDisplay d, float lift, float pitchDeg, float rollDeg, double cx, double cy, double cz,
                             double sx, double sy, double sz, double spinDeg) {
        Matrix4f m = new Matrix4f()
                .translate(0, lift, 0)
                .rotateX((float) Math.toRadians(pitchDeg))
                .rotateZ((float) Math.toRadians(rollDeg))
                .translate((float) cx, (float) cy, (float) cz)
                .rotateY((float) Math.toRadians(spinDeg))
                .translate((float) (-sx / 2), 0, (float) (-sz / 2))
                .scale((float) Math.max(sx, 1e-4), (float) Math.max(sy, 1e-4), (float) Math.max(sz, 1e-4));
        d.setInterpolationDelay(0);
        d.setInterpolationDuration(3);
        d.setTransformationMatrix(m);
    }

    @Override
    public void removeActor(String id) {
        long t0 = System.nanoTime();
        if (models != null) models.remove(id);
        removeLive(id);
        Visual v = actors.remove(id);
        if (v != null) for (Entity e : v.all()) if (e.isValid()) e.remove();
        if (plates != null) plates.unbound(id);
        perf.add(ActorPerf.Phase.REMOVE, t0);
    }

    // ------------------------------------------------------------------ particles & sounds

    @Override
    public void particles(Fx kind, List<double[]> points, int rgb, float size, boolean force) {
        if (disposed || points.isEmpty()) return;
        long t0 = System.nanoTime();
        Particle p = particle(kind);
        Object data;
        Class<?> type = p.getDataType();
        if (type == Void.class) data = null;
        else if (type == Particle.DustOptions.class) data = new Particle.DustOptions(Color.fromRGB(rgb & 0xFFFFFF), size);
        else if (type == Color.class) data = Color.fromRGB(rgb & 0xFFFFFF);
        else return;
        for (double[] pt : points) world.spawnParticle(p, pt[0], pt[1], pt[2], 1, 0, 0, 0, 0, data, force);
        particlesThisTick += points.size();
        perf.add(ActorPerf.Phase.PARTICLES, t0);
    }

    private static Particle particle(Fx kind) {
        return switch (kind) {
            case DUST -> Particle.DUST;
            case CRIT -> Particle.CRIT;
            case HEART -> Particle.HEART;
            case HAPPY -> Particle.HAPPY_VILLAGER;
            case END_ROD -> Particle.END_ROD;
            case ENCHANT -> Particle.ENCHANT;
            case CLOUD -> Particle.CLOUD;
            case FIREWORK -> Particle.FIREWORK;
            case SMOKE -> Particle.SMOKE;
            case WITCH -> Particle.WITCH;
            case DAMAGE -> Particle.DAMAGE_INDICATOR;
            case SPARK -> Particle.ELECTRIC_SPARK;
            case SOUL -> Particle.SOUL_FIRE_FLAME;
            case FLASH -> Particle.FLASH;
        };
    }

    @Override
    public void sound(String key, double[] at, float volume, float pitch) {
        if (disposed) return;
        long t0 = System.nanoTime();
        world.playSound(new Location(world, at[0], at[1], at[2]), key, SoundCategory.HOSTILE, volume, pitch);
        perf.add(ActorPerf.Phase.SOUND, t0);
    }

    // ------------------------------------------------------------------ lifecycle

    @Override
    public void dispose() {
        if (disposed) return;
        disposed = true;
        Map<String, Object> extra = new LinkedHashMap<>();
        extra.put("modelActors", modelActors());
        extra.put("blockActors", actors.size());
        extra.put("blockLook", blockLooks.report());
        if (models != null) {
            extra.put("transformsSent", models.transformsSent());
            extra.put("partMovesSkipped", models.movesSkipped());
            extra.put("platesSkipped", models.platesSkipped());
        }
        int lastCreated = entitiesCreatedThisTick(), lastParticles = particlesThisTick;
        long d0 = System.nanoTime();
        for (Visual v : actors.values()) for (Entity e : v.all()) if (e.isValid()) cleanup(e::remove);
        actors.clear();
        if (models != null) cleanup(models::dispose);
        for (Interaction proxy : interactions.values()) cleanup(proxy::remove);
        interactions.clear();
        for (BossBar bar : bars.values()) cleanup(bar::removeAll);
        bars.clear();
        cleanup(() -> {
            for (Entity e : world.getEntitiesByClasses(Display.class, Interaction.class))
                if (e.getScoreboardTags().contains(TAG) && e.getScoreboardTags().contains(sessionTag)) cleanup(e::remove);
        });
        if (plates != null) cleanup(plates::releaseAll);
        releaseTickets();
        extra.put("disposeMs", Math.round((System.nanoTime() - d0) / 1e3) / 1e3);
        // 局回收不在 render 计时内；每局只此一行
        if (perf.renders() > 0) log.info("[" + sessionId + "] [actor-perf] " + JsonWriter.write(perf.report(lastCreated, lastParticles, extra)));
    }

    private void releaseTickets() {
        for (long[] t : tickets) cleanup(() -> chunkTickets.release(world, (int) t[0], (int) t[1]));
        tickets.clear();
    }

    private void cleanup(Runnable release) {
        try { release.run(); }
        catch (RuntimeException ex) { warn.accept("[" + sessionId + "] 回收失败 " + ex); }
    }

    @Override
    public int liveEntities() {
        int n = 0;
        for (Visual v : actors.values()) for (Entity e : v.all()) if (e.isValid()) n++;
        return n + liveInteractions() + (models == null ? 0 : models.live());
    }

    @Override public long entitiesCreated() { return created + (models == null ? 0 : models.created()); }
    @Override public int entitiesCreatedThisTick() { return createdThisTick + (models == null ? 0 : models.createdThisTick()); }
    @Override public int particlesThisTick() { return particlesThisTick; }
    int lostVisuals() { return lost + (models == null ? 0 : models.lost()); }
    int modelActors() { return models == null ? 0 : models.actors(); }
    World world() { return world; }
    void plates(PlateVisibility<TextDisplay> p) { plates = p; }
}
