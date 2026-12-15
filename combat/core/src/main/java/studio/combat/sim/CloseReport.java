package studio.combat.sim;

import java.util.List;

/**
 * What {@link Simulation#close} released, so a host can tear down its own entities and effects idempotently.
 *
 * @param tick         committed ticks (frames 0..tick-1 exist); equals {@code outcome.durationTicks()} after a natural end
 * @param reason       the host's close reason ("closed" for {@link Simulation#close()})
 * @param finished     the run had reached its natural end (victory / wipe / timeout) before close
 * @param outcome      the unchanged natural outcome, or null when closed early
 * @param digest       chained digest of the committed ticks
 * @param midTick      close was requested from a callback inside {@code step()}; that partial tick was discarded
 * @param actors       ids of actors still present (not removed), alive or not, in processing order
 * @param spawned      the subset of {@code actors} spawned at runtime (summons and director spawns)
 * @param telegraphs   ids of telegraphs that were still pending and will never resolve
 * @param projectiles  ids of projectiles still in flight that will never land
 * @param droppedJobs    scheduled jobs discarded (phase timers, delays, repeats, status/shield expiry, lifetimes)
 * @param droppedInputs  queued inputs never applied
 * @param droppedPoses   queued poses never applied
 */
public record CloseReport(int tick, String reason, boolean finished, Outcome outcome, String digest, boolean midTick,
                          List<String> actors, List<String> spawned, List<Long> telegraphs, List<Long> projectiles,
                          int droppedJobs, int droppedInputs, int droppedPoses) {}
