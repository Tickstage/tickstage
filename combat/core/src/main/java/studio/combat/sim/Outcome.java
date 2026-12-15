package studio.combat.sim;

import studio.combat.model.Diagnostic;

import java.util.List;
import java.util.Map;

/**
 * Result of a finished run. {@code reason}: "victory" (one team left), "wipe" (nobody left), "timeout" (maxTicks reached).
 * {@code digest} is the chained per-tick state digest; equal digests mean identical runs.
 */
public record Outcome(String winner, String reason, int durationTicks, long seed, String digest, Map<String, String> phases,
                      Map<String, Map<String, Object>> stats, int rejectionCount, List<Diagnostic> rejections) {}
