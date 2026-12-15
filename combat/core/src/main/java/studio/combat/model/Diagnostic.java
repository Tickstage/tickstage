package studio.combat.model;

import java.util.LinkedHashMap;
import java.util.Map;

/**
 * One machine-readable problem. {@code path} is a JSONPath-like pointer into the input document
 * ({@code $.abilities[2].effects[0].radius}); {@code tick}/{@code actor} are set for runtime problems.
 */
public record Diagnostic(String severity, String code, String path, String message, String hint, Integer tick, String actor) {
    public static Diagnostic error(String code, String path, String message, String hint) {
        return new Diagnostic("error", code, path, message, hint, null, null);
    }

    public static Diagnostic warning(String code, String path, String message, String hint) {
        return new Diagnostic("warning", code, path, message, hint, null, null);
    }

    public static Diagnostic runtime(String code, int tick, String actor, String message, String hint) {
        return new Diagnostic("error", code, null, message, hint, tick, actor);
    }

    public boolean isError() { return "error".equals(severity); }

    public Map<String, Object> toJson() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("severity", severity);
        m.put("code", code);
        m.put("path", path);
        m.put("message", message);
        m.put("hint", hint);
        m.put("tick", tick);
        m.put("actor", actor);
        return m;
    }
}
