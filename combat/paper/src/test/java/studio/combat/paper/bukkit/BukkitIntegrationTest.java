package studio.combat.paper.bukkit;

import net.kyori.adventure.text.Component;
import net.kyori.adventure.text.serializer.plain.PlainTextComponentSerializer;
import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.NamespacedKey;
import org.bukkit.World;
import org.bukkit.attribute.AttributeInstance;
import org.bukkit.attribute.AttributeModifier;
import org.bukkit.command.CommandSender;
import org.bukkit.entity.Player;
import org.bukkit.entity.TextDisplay;
import org.junit.jupiter.api.Test;
import org.mockito.ArgumentCaptor;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.ProjectRegistry;
import studio.fx.player.api.FxHandle;
import studio.fx.player.api.StudioFxApi;
import studio.fx.player.runtime.PlayOptions;

import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

class BukkitIntegrationTest {
    @Test void actorYawUsesMovingEntityAndReleasesItWhenPlayerPluginStops() throws Exception {
        var api = mock(StudioFxApi.class);
        var fx = mock(FxHandle.class);
        var world = mock(World.class);
        var anchor = mock(TextDisplay.class);
        when(world.spawn(any(Location.class), eq(TextDisplay.class), org.mockito.ArgumentMatchers.<Consumer<TextDisplay>>any())).thenAnswer(call -> {
            call.<Consumer<TextDisplay>>getArgument(2).accept(anchor);
            return anchor;
        });
        when(api.play(eq("spark"), same(anchor), any())).thenReturn(fx);
        when(fx.isRunning()).thenReturn(true).thenThrow(new IllegalStateException("disabled"));
        try (var bukkit = mockStatic(Bukkit.class)) {
            bukkit.when(() -> Bukkit.getWorld("arena")).thenReturn(world);
            var bridge = new StudioFxBridge(null, api);
            var entry = new FxMap.Entry("cast", "spark", "actor", List.of(), 0, 40, 0, null, true, null);
            var handle = bridge.play(entry, "arena", new FxSink.Pose(0, 64, 1, 30), "session");
            verify(api).play("spark", anchor, new PlayOptions(true, false, 40, false, "session"));
            verify(api, never()).playAt(anyString(), any(), any());
            verify(anchor).setPersistent(false);
            verify(anchor).addScoreboardTag("session");
            assertTrue(handle.running());
            handle.move(new FxSink.Pose(3, 65, 2, 115));
            verify(anchor).teleport(new Location(world, 3, 65, 2, 115, 0));
            assertFalse(handle.running());
            verify(anchor).remove();
            handle.stop();
            verify(anchor, times(1)).remove();
        }
    }

    @Test void directReleaseRemovesOnlyOwnModifierAndKeepsHealthRatio() {
        var player = mock(Player.class);
        var max = mock(AttributeInstance.class);
        var key = new NamespacedKey("studiocombat", "live_max_health");
        when(max.getModifier(key)).thenReturn(mock(AttributeModifier.class)).thenReturn(null);
        when(max.getValue()).thenReturn(500.0, 20.0);
        when(player.getHealth()).thenReturn(125.0);
        BukkitPlayerPort.restore(player, max);
        BukkitPlayerPort.restore(player, max);
        verify(max).removeModifier(key);
        verify(max, never()).setBaseValue(anyDouble());
        verify(player).setHealth(5.0);
    }

    @Test void fxCommandListsProjectBindingsInsteadOfSandboxMap() {
        var plugin = mock(StudioCombatPlugin.class);
        var sender = mock(CommandSender.class);
        when(sender.hasPermission("studiocombat.admin")).thenReturn(true);
        var settings = mock(StudioCombatPlugin.Settings.class);
        when(plugin.settings()).thenReturn(settings);
        var fallback = FxMap.empty("sandbox");
        when(plugin.fxMap()).thenReturn(fallback);
        var fx = FxMap.parse("""
                {"format":"studio.combat.fxmap","version":1,"map":{"fx.cast":{"effect":"ts_ward"}}}
                """, "project");
        when(plugin.registry()).thenReturn(new ProjectRegistry.Snapshot<>(settings, fallback, Map.of(), Map.of(),
                Map.of("crystal", fx), List.of()));
        assertTrue(new CombatCommand(plugin).onCommand(sender, null, "scb", new String[]{"fx"}));
        var lines = ArgumentCaptor.forClass(Component.class);
        verify(sender, atLeastOnce()).sendMessage(lines.capture());
        String output = lines.getAllValues().stream().map(PlainTextComponentSerializer.plainText()::serialize).toList().toString();
        assertTrue(output.contains("crystal") && output.contains("ts_ward"), output);
        assertFalse(output.contains("sandbox"), output);
    }
}
