package studio.fx.player.format;

public record Issue(String code, String pointer, String message) {
    @Override
    public String toString() {
        return code + " " + (pointer.isEmpty() ? "/" : pointer) + ": " + message;
    }
}
