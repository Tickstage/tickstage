package studio.combat.model;

import java.util.List;

public final class EncounterException extends RuntimeException {
    private final List<Diagnostic> diagnostics;

    public EncounterException(List<Diagnostic> diagnostics) {
        super(diagnostics.isEmpty() ? "invalid encounter" : diagnostics.get(0).path() + ": " + diagnostics.get(0).message());
        this.diagnostics = List.copyOf(diagnostics);
    }

    public List<Diagnostic> diagnostics() { return diagnostics; }
}
