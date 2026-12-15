package studio.combat.paper.engine;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HexFormat;

/**
 * 一份场景输入的原文。{@code origin} 是来源（{@code builtin:prism-choir} 或文件路径），导出时原样附带，
 * 以便用核心 CLI 对同一份文本复现。
 */
public record ScenarioSource(String name, String origin, String json) {
    public String sha256() {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(json.getBytes(StandardCharsets.UTF_8)));
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }
}
