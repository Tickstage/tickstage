package studio.combat.ai.api;

import java.util.SplittableRandom;

public record DecisionContext(SplittableRandom random, Limits limits) {

    public static SplittableRandom derive(long seed, String actorId, int tick) {
        long h = seed * 0x9E3779B97F4A7C15L;
        for (int i = 0; i < actorId.length(); i++) h = (h ^ actorId.charAt(i)) * 0x100000001B3L;
        h ^= (long) tick * 0xC2B2AE3D27D4EB4FL;
        return new SplittableRandom(h);
    }
}
