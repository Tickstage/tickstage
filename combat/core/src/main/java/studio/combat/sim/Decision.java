package studio.combat.sim;

import studio.combat.model.Vec3;

public sealed interface Decision {
    String reason();
    String kind();

    record Cast(String ability, String target, Vec3 point, String reason) implements Decision { public String kind() { return "cast"; } }
    record Move(Vec3 point, String face, String reason) implements Decision { public String kind() { return "move"; } }
    record Hold(String face, String reason) implements Decision { public String kind() { return "hold"; } }
    record Release(String reason) implements Decision { public String kind() { return "release"; } }
    record Stop(String reason) implements Decision { public String kind() { return "stop"; } }

    static Decision cast(String ability, String target, String reason) { return new Cast(ability, target, null, reason); }
    static Decision castAt(String ability, Vec3 point, String reason) { return new Cast(ability, null, point, reason); }
    static Decision move(Vec3 point, String face, String reason) { return new Move(point, face, reason); }
    static Decision hold(String face, String reason) { return new Hold(face, reason); }
    static Decision release(String reason) { return new Release(reason); }
    static Decision stop(String reason) { return new Stop(reason); }
}
