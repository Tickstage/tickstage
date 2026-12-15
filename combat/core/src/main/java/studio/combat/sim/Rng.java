package studio.combat.sim;

import java.nio.charset.StandardCharsets;

/**
 * SplitMix64. Every consumer gets its own stream derived from (seed, stream name), so adding a consumer
 * or changing how often one draws never shifts the numbers another one sees.
 */
public final class Rng {
    private long state;

    public Rng(long seed) { this.state = seed; }

    public static Rng derive(long seed, String stream) { return new Rng(mix(seed ^ fnv(stream))); }

    public long nextLong() {
        state += 0x9E3779B97F4A7C15L;
        return mix(state);
    }

    /** Uniform in [0, 1) with 53 bits. */
    public double nextDouble() { return (nextLong() >>> 11) * 0x1.0p-53; }

    public int nextInt(int bound) {
        if (bound <= 0) throw new IllegalArgumentException("bound must be positive");
        return (int) Math.floorMod(nextLong(), (long) bound);
    }

    long state() { return state; }

    static long mix(long z) {
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    public static long fnv(String s) {
        long h = 0xcbf29ce484222325L;
        for (byte b : s.getBytes(StandardCharsets.UTF_8)) { h ^= (b & 0xff); h *= 0x100000001b3L; }
        return h;
    }
}
