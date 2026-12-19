package studio.combat.sim;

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

    String cancelledBecause() {
        for (Scope s = this; s != null; s = s.parent) if (s.cancelReason != null) return s.cancelReason;
        return null;
    }

    void cancel(String reason) { if (cancelReason == null) cancelReason = reason; }
}
