package studio.combat.sim;

/** Observer for events and end-of-tick snapshots (replay recorder, Paper bridge, tests). Must not mutate the simulation. */
public interface CombatListener {
    default void onEvent(CombatEvent e) {}

    /** Called after tick {@code tick} is fully processed; the world view reflects the post-tick state. */
    default void onTickEnd(int tick, WorldView world) {}

    /**
     * An input taken off the queue at its own tick, before its legality check (the result shows up as effects or as a
     * {@code reject} event). Late inputs are not reported. {@code fromEncounter}: it came from the encounter's {@code inputs}.
     */
    default void onInput(Input input, boolean fromEncounter) {}

    /** Same as {@link #onInput} for poses. */
    default void onPose(Pose pose, boolean fromEncounter) {}

    /** Called once by {@link Simulation#close}; no other callback follows it. */
    default void onClose(CloseReport report) {}
}
