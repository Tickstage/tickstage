package studio.combat.sim;

import studio.combat.model.Diagnostic;

import java.util.List;
import java.util.Map;

public record Outcome(String winner, String reason, int durationTicks, long seed, String digest, Map<String, String> phases,
                      Map<String, Map<String, Object>> stats, int rejectionCount, List<Diagnostic> rejections) {}
