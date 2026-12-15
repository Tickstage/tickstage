package studio.combat.paper.engine;

import studio.combat.json.Json;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Set;

record BundleJson(String path, Map<String, Object> fields) {
    static BundleJson read(Path file) throws IOException {
        return object(file.toString(), Json.parse(Files.readString(file)));
    }

    @SuppressWarnings("unchecked")
    static BundleJson object(String path, Object value) {
        if (!(value instanceof Map<?, ?>)) throw new IllegalArgumentException(path + " 应为对象");
        return new BundleJson(path, (Map<String, Object>) value);
    }

    IllegalArgumentException bad(String key) { return new IllegalArgumentException(path + "." + key + " 缺失或无效"); }
    Object get(String key) { return fields.get(key); }
    BundleJson child(String key) { return object(path + "." + key, get(key)); }
    BundleJson optional(String key) { return fields.containsKey(key) ? child(key) : new BundleJson(path + "." + key, Map.of()); }

    void header(String format) {
        if (!format.equals(get("format"))) throw bad("format");
        if (!Long.valueOf(1).equals(get("version"))) throw bad("version");
    }

    String text(String key) {
        if (get(key) instanceof String s && !s.isBlank()) return s;
        throw bad(key);
    }

    String string(String key, String fallback) { return get(key) == null ? fallback : text(key); }

    String choice(String key, String fallback, String... choices) {
        String value = fields.containsKey(key) ? text(key) : fallback;
        if (value == null || !Set.of(choices).contains(value)) throw bad(key);
        return value;
    }

    boolean flag(String key, boolean fallback) {
        if (!fields.containsKey(key)) return fallback;
        if (get(key) instanceof Boolean b) return b;
        throw bad(key);
    }

    double number(String key, double fallback, double min, double max) {
        if (!fields.containsKey(key) && !Double.isNaN(fallback)) return fallback;
        if (get(key) instanceof Number n && n.doubleValue() >= min && n.doubleValue() <= max) return n.doubleValue();
        throw bad(key);
    }

    int integer(String key, int fallback, int min, int max) {
        if (!fields.containsKey(key) && fallback >= min) return fallback;
        if (get(key) instanceof Long n && n >= min && n <= max) return n.intValue();
        throw bad(key);
    }

    List<?> array(String key) {
        if (get(key) instanceof List<?> list) return list;
        throw bad(key);
    }

    List<String> strings(String key) {
        if (!fields.containsKey(key)) return List.of();
        return array(key).stream().map(v -> {
            if (v instanceof String s) return s;
            throw bad(key);
        }).toList();
    }
}
