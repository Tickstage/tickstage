package studio.fx.player.api;

public final class FxException extends Exception {
    public enum Code { UNKNOWN_EFFECT, LIMIT_REACHED, CANCELLED, INVALID_ANCHOR }

    private final Code code;

    public FxException(Code code, String message) {
        super(message);
        this.code = code;
    }

    public Code code() {
        return code;
    }
}
