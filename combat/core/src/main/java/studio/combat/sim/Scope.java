package studio.combat.sim;

/**
 * Cancellation scope. Tree: encounter -> actor -> phase -> cast/effect -> ...
 * Cancelling a scope cancels every descendant (checked by walking the parent chain), so a scheduled action
 * whose scope or any ancestor was cancelled never runs: no late damage after a phase change or death.
 */
final class Scope {
    final long id;
    final Scope parent;
    final String label;
    private String cancelReason;

    Scope(long id, Scope parent, String label) { this.id = id; this.parent = parent; this.label = label; }

    boolean active() {
        for (Scope s = this; s != null; s = s.parent) if (s.cancelReason != null) return false;
        return true;
    }

    /** The reason of the nearest cancelled ancestor-or-self, or null. */
    String cancelledBecause() {
        for (Scope s = this; s != null; s = s.parent) if (s.cancelReason != null) return s.cancelReason;
        return null;
    }

    void cancel(String reason) { if (cancelReason == null) cancelReason = reason; }
}
