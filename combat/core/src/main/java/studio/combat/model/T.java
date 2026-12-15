package studio.combat.model;

import java.util.List;

/** A field type in the declarative document schema. The same definitions drive validation, `schema` and `describe`. */
public final class T {
    public enum Kind { STRING, INT, NUMBER, BOOL, VEC3, OBJECT, ARRAY, MAP, UNION, ANY }

    final Kind kind;
    final String ref;
    final T item;
    final List<String> enums;
    final Double min, max;
    final Object constant;
    final Integer minItems;
    final String pattern;

    private T(Kind kind, String ref, T item, List<String> enums, Double min, Double max, Object constant, Integer minItems, String pattern) {
        this.kind = kind; this.ref = ref; this.item = item; this.enums = enums; this.min = min; this.max = max;
        this.constant = constant; this.minItems = minItems; this.pattern = pattern;
    }

    public static T str() { return new T(Kind.STRING, null, null, null, null, null, null, null, null); }
    public static T id() { return new T(Kind.STRING, null, null, null, null, null, null, null, "^[a-z0-9][a-z0-9_.-]*$"); }
    public static T oneOf(String... v) { return new T(Kind.STRING, null, null, List.of(v), null, null, null, null, null); }
    public static T constStr(String v) { return new T(Kind.STRING, null, null, null, null, null, v, null, null); }
    public static T integer(double min, double max) { return new T(Kind.INT, null, null, null, min, max, null, null, null); }
    public static T constInt(long v) { return new T(Kind.INT, null, null, null, (double) v, (double) v, v, null, null); }
    public static T num(double min, double max) { return new T(Kind.NUMBER, null, null, null, min, max, null, null, null); }
    public static T bool() { return new T(Kind.BOOL, null, null, null, null, null, null, null, null); }
    public static T vec3() { return new T(Kind.VEC3, null, null, null, null, null, null, null, null); }
    public static T obj(String ref) { return new T(Kind.OBJECT, ref, null, null, null, null, null, null, null); }
    public static T union(String ref) { return new T(Kind.UNION, ref, null, null, null, null, null, null, null); }
    public static T array(T item) { return new T(Kind.ARRAY, null, item, null, null, null, null, null, null); }
    public static T array(T item, int minItems) { return new T(Kind.ARRAY, null, item, null, null, null, null, minItems, null); }
    public static T map(T value) { return new T(Kind.MAP, null, value, null, null, null, null, null, null); }
    public static T any() { return new T(Kind.ANY, null, null, null, null, null, null, null, null); }

    public String describe() {
        return switch (kind) {
            case STRING -> enums != null ? String.join("|", enums) : constant != null ? "\"" + constant + "\"" : pattern != null ? "id" : "string";
            case INT -> "integer" + range();
            case NUMBER -> "number" + range();
            case BOOL -> "boolean";
            case VEC3 -> "[x,y,z]";
            case OBJECT, UNION -> ref;
            case ARRAY -> item.describe() + "[]";
            case MAP -> "{string: " + item.describe() + "}";
            case ANY -> "any";
        };
    }

    private String range() {
        if (constant != null) return " = " + constant;
        if (min == null && max == null) return "";
        String lo = min == null || min == -Double.MAX_VALUE ? "" : fmt(min);
        String hi = max == null || max == Double.MAX_VALUE ? "" : fmt(max);
        return " [" + lo + ".." + hi + "]";
    }

    private static String fmt(double d) { return d == Math.rint(d) ? Long.toString((long) d) : Double.toString(d); }
}
