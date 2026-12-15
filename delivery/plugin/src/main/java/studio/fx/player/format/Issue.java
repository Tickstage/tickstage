package studio.fx.player.format;

/** 校验问题：code 与 pointer（JSON Pointer）和打包器 studio-fx 保持一致。 */
public record Issue(String code, String pointer, String message) {
    @Override
    public String toString() {
        return code + " " + (pointer.isEmpty() ? "/" : pointer) + ": " + message;
    }
}
