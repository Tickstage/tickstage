package studio.combat.paper;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import studio.combat.paper.engine.RewardMailbox;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.UUID;

import static org.junit.jupiter.api.Assertions.*;

class RewardMailboxTest {
    @TempDir Path root;

    @Test void survivesRestartAndSkipsAlreadySavedReceipt() throws Exception {
        var box = new RewardMailbox(root);
        UUID id = UUID.randomUUID();
        byte[] stacks = {10, 20, 30};
        box.enqueue(id, 12, stacks);
        Path saved;
        try (var files = Files.list(root.resolve(id.toString()))) { saved = files.findFirst().orElseThrow(); }
        byte[] copy = Files.readAllBytes(saved);
        var player = new RewardMailbox.Recipient() {
            String receipt;
            int given;
            @Override public String lastReceipt() { return receipt; }
            @Override public void deposit(int xp, byte[] data) {
                assertArrayEquals(stacks, data);
                given += xp;
            }
            @Override public void saveReceipt(String value) { receipt = value; }
        };
        assertEquals(0, box.claim(UUID.randomUUID(), player));
        box = new RewardMailbox(root);
        assertEquals(1, box.claim(id, player));
        assertEquals(12, player.given);
        Files.write(saved, copy);
        box.enqueue(id, 4, stacks);
        assertEquals(1, box.claim(id, player));
        assertEquals(16, player.given);
        assertEquals(0, box.claim(id, player));
        assertFalse(Files.exists(saved));
    }
}
