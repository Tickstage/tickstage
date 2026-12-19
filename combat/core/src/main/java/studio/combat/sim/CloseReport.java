package studio.combat.sim;

import java.util.List;

public record CloseReport(int tick, String reason, boolean finished, Outcome outcome, String digest, boolean midTick,
                          List<String> actors, List<String> spawned, List<Long> telegraphs, List<Long> projectiles,
                          int droppedJobs, int droppedInputs, int droppedPoses) {}
