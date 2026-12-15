package studio.combat.paper;

import org.junit.jupiter.api.Test;
import studio.combat.paper.engine.ActorFrame;
import studio.combat.paper.engine.ActorLook;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.PlateVisibility;
import studio.combat.paper.engine.PlayerPort;
import studio.combat.paper.engine.SessionConfig;
import studio.combat.paper.engine.Stage;

import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;

import static org.junit.jupiter.api.Assertions.*;

/**
 * 完整接管时只对操作者本人隐藏其角色名牌：替身双观察者（操作者 A、旁观队友 B）验收，
 * 覆盖交还/离开/死亡/换世界/离场/断线重连/强停/禁用/自然结束保留期/补建/同局多次接管/不同会话，以及状态不变时零调用。
 */
class PlateVisibilityTest {
    static final UUID A = UUID.fromString("00000000-0000-0000-0000-0000000000aa");
    static final UUID B = UUID.fromString("00000000-0000-0000-0000-0000000000bb");
    static final String STAR = "starcaller", MENDER = "mender";

    record Plate(String session, String actor, int gen) {}

    /** 替身观察者：每名玩家一个"客户端"，记录它看不到哪些名牌；断线即丢弃该客户端状态（与 Paper 重连后新玩家对象一致）。 */
    static final class Viewers implements PlateVisibility.Viewers<Plate> {
        final Set<UUID> online = new HashSet<>(Set.of(A, B));
        final Map<UUID, Set<Plate>> hidden = new HashMap<>();
        int hides, shows;

        @Override public boolean hide(UUID u, Plate p) {
            hides++;
            if (!online.contains(u)) return false;
            hidden.computeIfAbsent(u, k -> new HashSet<>()).add(p);
            return true;
        }

        @Override public void show(UUID u, Plate p) {
            shows++;
            Set<Plate> s = hidden.get(u);
            if (s != null) s.remove(p);
        }

        void disconnect(UUID u) { online.remove(u); hidden.remove(u); }

        int calls() { return hides + shows; }

        boolean sees(UUID u, Plate p) { return p != null && !hidden.getOrDefault(u, Set.of()).contains(p); }

        boolean nothingHidden() { return hidden.values().stream().allMatch(Set::isEmpty); }
    }

    /** 与 DisplayStage 相同的挂钩时机：生成/补建名牌后 bound，移除后 unbound，回收时 releaseAll。 */
    static final class PlateStage implements Stage {
        final Fakes.FakeStage inner = new Fakes.FakeStage();
        final String sid;
        final PlateVisibility<Plate> vis;
        final Map<String, Plate> plates = new HashMap<>();
        int gen;

        PlateStage(String sid, PlateVisibility<Plate> vis) { this.sid = sid; this.vis = vis; }

        void newPlate(String id) {
            Plate p = new Plate(sid, id, ++gen);
            plates.put(id, p);
            vis.bound(id, p);
        }

        @Override public void beginTick() { inner.beginTick(); }
        @Override public void spawnActor(String id, ActorLook look, ActorFrame f) { inner.spawnActor(id, look, f); newPlate(id); }
        @Override public void updateActor(String id, ActorFrame f) { inner.updateActor(id, f); }
        @Override public void removeActor(String id) { inner.removeActor(id); plates.remove(id); vis.unbound(id); }
        @Override public void particles(Fx kind, List<double[]> points, int rgb, float size, boolean force) { inner.particles(kind, points, rgb, size, force); }
        @Override public void sound(String key, double[] at, float volume, float pitch) { inner.sound(key, at, volume, pitch); }

        @Override public void dispose() {
            if (inner.disposed) return;
            inner.dispose();
            plates.clear();
            vis.releaseAll();
        }

        @Override public int liveEntities() { return inner.liveEntities(); }
        @Override public long entitiesCreated() { return inner.entitiesCreated(); }
        @Override public int entitiesCreatedThisTick() { return inner.entitiesCreatedThisTick(); }
        @Override public int particlesThisTick() { return inner.particlesThisTick(); }
    }

    /** 一局：会话 + 名牌对账器，tick 与 SessionManager.Entry#tick 相同（先推进，再对账）。 */
    static final class Game {
        final CombatSession s;
        final PlateStage stage;
        final PlateVisibility<Plate> vis;
        final Fakes.FakePort port;

        Game(String id, Viewers viewers, Fakes.FakePort port, SessionConfig cfg) throws Exception {
            this.port = port;
            this.vis = new PlateVisibility<>(viewers);
            this.stage = new PlateStage(id, vis);
            this.s = CombatSession.open(id, Fakes.builtin("prism-choir"), null, "arena_world", 1000.5, 70, -200.5, stage,
                    FxSink.absent("none"), FxMap.empty("none"), new Fakes.RecordingCaps(), cfg, port, m -> {});
            s.onClosed(vis::releaseAll);
        }

        void tick(int n) {
            for (int k = 0; k < n; k++) {
                s.tick();
                vis.sync(s.selfHiddenPlates());
            }
        }

        Plate plate(String actor) { return stage.plates.get(actor); }

        boolean bodyHidden(String actor) { return stage.inner.actors.get(actor).bodyHidden(); }
    }

    static Game game(String id, Viewers v) throws Exception { return game(id, v, Fakes.cfg(0, 0)); }

    static Game game(String id, Viewers v, SessionConfig cfg) throws Exception {
        Fakes.FakePort port = new Fakes.FakePort();
        port.poses.put(A, TakeoverTest.at(2, -6, 0));
        port.poses.put(B, TakeoverTest.at(-2, -6, 0));
        Game g = new Game(id, v, port, cfg);
        g.tick(10);
        assertTrue(g.s.join(A).startsWith("§a"));
        assertTrue(g.s.join(B).startsWith("§a"));
        return g;
    }

    static void take(Game g, UUID u, String actor, boolean skillsOnly) {
        String msg = g.s.take(u, actor, skillsOnly);
        assertTrue(msg.contains("已接管"), msg);
    }

    /** A 看不到 actor 的名牌，B 看得到；其余名牌两人都看得到。 */
    static void onlyAHides(Game g, Viewers v, String actor) {
        for (Map.Entry<String, Plate> e : g.stage.plates.entrySet()) {
            assertTrue(v.sees(B, e.getValue()), "旁观者 B 始终看得到 " + e.getKey());
            assertEquals(!e.getKey().equals(actor), v.sees(A, e.getValue()), "A 对 " + e.getKey());
        }
    }

    static void allVisible(Game g, Viewers v) {
        for (Plate p : g.stage.plates.values()) {
            assertTrue(v.sees(A, p), "A 看得到 " + p);
            assertTrue(v.sees(B, p), "B 看得到 " + p);
        }
        assertEquals(0, g.vis.hiddenNow());
    }

    @Test
    void fullTakeoverHidesOwnPlateOnlyFromOperatorAndSendsNothingWhileStable() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv1", v);
        allVisible(g, v);
        assertEquals(0, v.calls(), "无人接管时不发任何可见性调用");

        take(g, A, STAR, false);
        g.tick(1);
        assertTrue(g.bodyHidden(STAR), "身体按 bodyHidden 隐藏");
        onlyAHides(g, v, STAR);
        assertEquals(1, v.hides);
        assertEquals(A, g.vis.hiddenFrom(STAR));

        int calls = v.calls();
        g.tick(200);
        assertEquals(calls, v.calls(), "状态不变的 200 tick 内零调用");
        onlyAHides(g, v, STAR);

        // 队友 B 仅技能代管：照常看得到所有名牌（包括自己代管的角色），A 的隐藏不受影响
        take(g, B, MENDER, true);
        g.tick(5);
        assertFalse(g.bodyHidden(MENDER));
        onlyAHides(g, v, STAR);
        assertEquals(calls, v.calls());
    }

    @Test
    void poseHoldKeepsPlateHiddenAndDoesNotFlap() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv2", v);
        take(g, A, STAR, false);
        g.tick(3);
        int calls = v.calls();
        // 站到场地外但仍在 leaveDistance 内：身体显示出来让玩家走回，名牌仍不贴脸
        g.port.poses.put(A, TakeoverTest.at(17, 0, 0));
        g.tick(5);
        assertEquals(STAR, g.s.controlledBy(A));
        assertFalse(g.bodyHidden(STAR));
        onlyAHides(g, v, STAR);
        g.port.poses.put(A, TakeoverTest.at(2, -6, 0));
        g.tick(5);
        onlyAHides(g, v, STAR);
        assertEquals(calls, v.calls(), "暂停/恢复跟随不反复 hide/show");
    }

    @Test
    void everyReturnPathRestoresThePlate() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv3", v);

        // 交还
        take(g, A, STAR, false);
        g.tick(1);
        onlyAHides(g, v, STAR);
        g.s.untake(A, "test");
        g.tick(1);
        allVisible(g, v);

        // 退出
        take(g, A, STAR, false);
        g.tick(1);
        onlyAHides(g, v, STAR);
        g.s.leave(A, "test");
        g.tick(1);
        allVisible(g, v);
        g.s.join(A);

        // 玩家死亡（SessionManager.playerDied 与 feedPlayers 两条路径）
        take(g, A, STAR, false);
        g.tick(1);
        g.s.untakeAndNotify(A, "玩家死亡");
        g.tick(1);
        allVisible(g, v);
        take(g, A, STAR, false);
        g.tick(1);
        PlayerPort.Pose p = TakeoverTest.at(2, -6, 0);
        g.port.poses.put(A, new PlayerPort.Pose(p.world(), p.x(), p.y(), p.z(), p.yaw(), p.eyeY(), p.lookX(), p.lookY(), p.lookZ(), true));
        g.tick(1);
        assertNull(g.s.controlledBy(A));
        allVisible(g, v);
        g.port.poses.put(A, p);

        // 换世界
        take(g, A, STAR, false);
        g.tick(1);
        g.port.poses.put(A, new PlayerPort.Pose("other_world", p.x(), p.y(), p.z(), p.yaw(), p.eyeY(), p.lookX(), p.lookY(), p.lookZ(), false));
        g.tick(1);
        assertNull(g.s.controlledBy(A));
        allVisible(g, v);
        g.port.poses.put(A, p);

        // 离场超过 leaveDistance
        take(g, A, STAR, false);
        g.tick(1);
        g.port.poses.put(A, TakeoverTest.at(40, 0, 0));
        g.tick(1);
        assertNull(g.s.controlledBy(A));
        allVisible(g, v);
        g.port.poses.put(A, p);

        assertEquals(v.hides, v.shows, "每次隐藏都恰好恢复一次");
        assertTrue(v.nothingHidden());
    }

    @Test
    void disconnectAndReconnectLeavesNoStaleStateAndHidesAgainOnRetake() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv4", v);
        take(g, A, STAR, false);
        g.tick(1);
        onlyAHides(g, v, STAR);

        v.disconnect(A);
        g.port.poses.remove(A);
        g.tick(2);
        assertFalse(g.s.hasParticipant(A));
        assertEquals(0, g.vis.hiddenNow(), "离线玩家的隐藏记录已丢弃");
        int calls = v.calls();
        g.tick(20);
        assertEquals(calls, v.calls(), "离线后不再重试");

        // 重连：新客户端本来看得见；再接管则重新隐藏
        v.online.add(A);
        g.port.poses.put(A, TakeoverTest.at(2, -6, 0));
        allVisible(g, v);
        g.s.join(A);
        take(g, A, STAR, false);
        g.tick(1);
        onlyAHides(g, v, STAR);
    }

    @Test
    void repeatedAndSwitchedTakeoversInOneSession() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv5", v);
        for (int k = 0; k < 5; k++) {
            take(g, A, STAR, false);
            g.tick(2);
            onlyAHides(g, v, STAR);
            g.s.untake(A, "loop");
            g.tick(2);
            allVisible(g, v);
        }
        assertEquals(5, v.hides);
        assertEquals(5, v.shows);

        // 直接换接管：旧角色恢复、新角色隐藏
        take(g, A, STAR, false);
        g.tick(1);
        take(g, A, MENDER, false);
        g.tick(1);
        onlyAHides(g, v, MENDER);
        assertTrue(v.sees(A, g.plate(STAR)));

        // 两人各完整接管一个：各自只看不到自己的
        take(g, B, STAR, false);
        g.tick(1);
        assertFalse(v.sees(A, g.plate(MENDER)));
        assertTrue(v.sees(A, g.plate(STAR)));
        assertFalse(v.sees(B, g.plate(STAR)));
        assertTrue(v.sees(B, g.plate(MENDER)));

        // B 交还后 A 接手同一角色：名牌从对 B 隐藏转为对 A 隐藏
        g.s.untake(B, "swap");
        g.s.untake(A, "swap");
        take(g, A, STAR, false);
        g.tick(1);
        onlyAHides(g, v, STAR);

        // 完整接管改成仅技能：名牌恢复
        take(g, A, STAR, true);
        g.tick(1);
        allVisible(g, v);
    }

    @Test
    void respawnedPlateIsHiddenAgainAndOldHandleReleased() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv6", v);
        // 未隐藏时补建：不发任何调用
        int calls = v.calls();
        g.stage.newPlate(MENDER);
        assertEquals(calls, v.calls());

        take(g, A, STAR, false);
        g.tick(1);
        Plate old = g.plate(STAR);
        g.stage.newPlate(STAR);
        Plate fresh = g.plate(STAR);
        assertNotEquals(old, fresh);
        assertFalse(v.sees(A, fresh), "补建的名牌立即对操作者隐藏（不等下一次期望变化）");
        assertTrue(v.sees(B, fresh));
        assertFalse(v.hidden.getOrDefault(A, Set.of()).contains(old), "旧实体的记录已释放");
        assertEquals(1, g.vis.hiddenNow());
        int after = v.calls();
        g.tick(30);
        assertEquals(after, v.calls());

        // 补建后再交还：恢复的是新实体
        g.s.untake(A, "test");
        g.tick(1);
        allVisible(g, v);
        assertTrue(v.nothingHidden());
    }

    @Test
    void forceStopAndDisableReleaseEverything() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv7", v);
        take(g, A, STAR, false);
        take(g, B, MENDER, false);
        g.tick(1);
        assertEquals(2, g.vis.hiddenNow());
        g.s.stop(true);
        assertEquals(CombatSession.State.CLOSED, g.s.state());
        assertEquals(0, g.vis.hiddenNow());
        assertTrue(g.vis.closed());
        assertTrue(v.nothingHidden());
        int calls = v.calls();
        g.tick(10);
        assertEquals(calls, v.calls(), "回收后不再有任何调用");

        Game d = game("pv7b", v);
        take(d, A, STAR, false);
        d.tick(1);
        d.s.cleanup("plugin_disable");
        assertEquals(0, d.vis.hiddenNow());
        assertTrue(v.nothingHidden());
    }

    @Test
    void endedSessionKeepsPlateHiddenDuringLingerThenReleases() throws Exception {
        Viewers v = new Viewers();
        Game g = game("pv8", v, Fakes.cfg(0, 40));
        take(g, A, STAR, false);
        g.tick(1);
        g.s.stop(false);
        assertEquals(CombatSession.State.STOPPED, g.s.state());
        assertNull(g.s.controlledBy(A), "结束时接管关系已清空");
        int calls = v.calls();
        g.tick(10);
        onlyAHides(g, v, STAR);
        assertEquals(calls, v.calls(), "保留期内冻结帧仍在玩家脚下，名牌不还到眼前");

        // 保留期内退出：立即恢复
        g.s.leave(A, "test");
        g.tick(1);
        allVisible(g, v);
        g.tick(40);
        assertEquals(CombatSession.State.CLOSED, g.s.state());
        assertTrue(v.nothingHidden());

        // 自然结束 + 保留期，保留期结束回收后无残留
        Game n = game("pv8b", v, Fakes.cfg(20, 0));
        take(n, A, STAR, false);
        int guard = 0;
        while (n.s.state() == CombatSession.State.RUNNING && guard++ < 100_000) n.tick(1);
        assertEquals(CombatSession.State.FINISHED, n.s.state());
        onlyAHides(n, v, STAR);
        n.tick(25);
        assertEquals(CombatSession.State.CLOSED, n.s.state());
        assertEquals(0, n.vis.hiddenNow());
        assertTrue(v.nothingHidden());
    }

    @Test
    void sessionsAreIndependent() throws Exception {
        Viewers v = new Viewers();
        Game g1 = game("pvA", v);
        Fakes.FakePort port2 = new Fakes.FakePort();
        port2.poses.put(A, TakeoverTest.at(2, -6, 0));
        port2.poses.put(B, TakeoverTest.at(-2, -6, 0));
        Game g2 = new Game("pvB", v, port2, Fakes.cfg(0, 0));
        g2.tick(10);
        g2.s.join(A);
        g2.s.join(B);

        take(g1, A, STAR, false);
        take(g2, B, STAR, false);
        g1.tick(1);
        g2.tick(1);
        assertFalse(v.sees(A, g1.plate(STAR)));
        assertTrue(v.sees(B, g1.plate(STAR)));
        assertFalse(v.sees(B, g2.plate(STAR)));
        assertTrue(v.sees(A, g2.plate(STAR)), "同名角色在另一局不受影响");

        g1.s.stop(true);
        g2.tick(5);
        assertTrue(v.hidden.getOrDefault(A, Set.of()).isEmpty(), "关掉的局对 A 的隐藏已释放");
        assertFalse(v.sees(B, g2.plate(STAR)), "关掉一局不影响另一局");
        assertEquals(1, g2.vis.hiddenNow());
    }

    @Test
    void sameIdReopenedSessionStartsClean() throws Exception {
        Viewers v = new Viewers();
        Game old = game("pvR", v);
        take(old, A, STAR, false);
        old.tick(1);
        old.s.stop(true);
        assertTrue(v.nothingHidden());

        Game g = game("pvR", v);
        assertEquals(0, g.vis.hiddenNow(), "旧局记录不带入同 id 新局");
        allVisible(g, v);
        take(g, A, STAR, false);
        g.tick(1);
        onlyAHides(g, v, STAR);
        int calls = v.calls();
        old.tick(5);
        old.vis.sync(Map.of(STAR, B));
        assertEquals(calls, v.calls(), "已回收的旧对账器不再发任何调用");
        onlyAHides(g, v, STAR);
    }

    @Test
    void reconcilerUnitEdges() {
        Viewers v = new Viewers();
        PlateVisibility<Plate> vis = new PlateVisibility<>(v);
        Plate p1 = new Plate("u", "x", 1);
        vis.sync(Map.of("x", A));
        assertEquals(0, v.calls(), "名牌尚未生成时不调用");
        vis.bound("x", p1);
        assertFalse(v.sees(A, p1));
        vis.bound("x", p1);
        assertEquals(1, v.calls(), "同一实体重复登记不调用");
        vis.sync(Map.of("x", A));
        assertEquals(1, v.calls());

        // 离线玩家：hide 失败不记账
        v.online.remove(B);
        Plate p2 = new Plate("u", "y", 1);
        vis.bound("y", p2);
        vis.sync(Map.of("x", A, "y", B));
        assertNull(vis.hiddenFrom("y"));

        vis.unbound("x");
        assertTrue(v.sees(A, p1));
        assertEquals(0, vis.hiddenNow());
        vis.releaseAll();
        vis.releaseAll();
        vis.bound("x", new Plate("u", "x", 2));
        vis.sync(Map.of("x", A));
        assertEquals(0, vis.hiddenNow(), "回收后忽略一切调用");
        assertTrue(v.nothingHidden());
    }
}
