package studio.combat.sim;

public interface CombatListener {
    default void onEvent(CombatEvent e) {}

    default void onTickEnd(int tick, WorldView world) {}

    default void onInput(Input input, boolean fromEncounter) {}

    default void onPose(Pose pose, boolean fromEncounter) {}

    default void onClose(CloseReport report) {}
}
