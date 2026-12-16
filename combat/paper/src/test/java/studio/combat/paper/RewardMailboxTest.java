package studio.combat.paper;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import studio.combat.paper.engine.RewardMailbox;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.StandardOpenOption;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.UUID;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

class RewardMailboxTest {
    @TempDir Path root;

    @Test void survivesRestartAndSkipsAlreadySavedReceipt() throws Exception {
        var box = new RewardMailbox(root, msg -> fail(msg));
        UUID id = UUID.randomUUID();
        byte[] stacks = {10, 20, 30};
        box.enqueue(id, 12, stacks);
        Path saved;
        try (var files = Files.list(root.resolve(id.toString()))) { saved = files.findFirst().orElseThrow(); }
        byte[] copy = Files.readAllBytes(saved);
        var player = new RewardMailbox.Recipient() {
            String receipt;
            int given;
            @Override public String receipts() { return receipt; }
            @Override public void deposit(int xp, byte[] data) {
                assertArrayEquals(stacks, data);
                given += xp;
            }
            @Override public void saveReceipts(String value) { receipt = value; }
        };
        assertEquals(0, box.claim(UUID.randomUUID(), player));
        box = new RewardMailbox(root, msg -> fail(msg));
        assertEquals(1, box.claim(id, player));
        assertEquals(12, player.given);
        Files.write(saved, copy);
        box.enqueue(id, 4, stacks);
        assertEquals(1, box.claim(id, player));
        assertEquals(16, player.given);
        Files.write(saved, copy);
        assertEquals(0, box.claim(id, player));
        assertEquals(16, player.given);
        assertFalse(Files.exists(saved));
    }

    @Test void corruptRewardIsQuarantinedWithoutBlockingNextFile() throws Exception {
        var warnings = new ArrayList<String>();
        var box = new RewardMailbox(root, warnings::add);
        UUID id = UUID.randomUUID();
        box.enqueue(id, 15, new byte[]{42});
        Path bad = root.resolve(id.toString()).resolve("!broken.reward");
        Files.write(bad, new byte[]{1, 2});
        var player = new RewardMailbox.Recipient() {
            int given;
            @Override public String receipts() { return null; }
            @Override public void deposit(int xp, byte[] stacks) { given += xp; }
            @Override public void saveReceipts(String receipts) {}
        };
        assertEquals(1, box.claim(id, player));
        assertEquals(15, player.given);
        assertFalse(Files.exists(bad));
        assertArrayEquals(new byte[]{1, 2}, Files.readAllBytes(bad.resolveSibling("!broken.reward.bad")));
        assertEquals(0, box.claim(id, player));
        assertEquals(1, warnings.size());
        assertTrue(warnings.getFirst().contains("!broken.reward"));
    }

    @Test void failedSyncNeverPublishesReward() throws Exception {
        UUID id = UUID.randomUUID();
        var box = new RewardMailbox(root, msg -> fail(msg));
        var channel = mock(FileChannel.class);
        when(channel.write(any(ByteBuffer.class))).thenAnswer(call -> {
            ByteBuffer data = call.getArgument(0);
            int written = data.remaining();
            data.position(data.limit());
            return written;
        });
        doThrow(new IOException("sync failed")).when(channel).force(true);
        try (var files = mockStatic(FileChannel.class)) {
            files.when(() -> FileChannel.open(any(Path.class), eq(StandardOpenOption.WRITE))).thenReturn(channel);
            assertThrows(IOException.class, () -> box.enqueue(id, 5, new byte[]{1}));
            var order = inOrder(channel);
            order.verify(channel).write(any(ByteBuffer.class));
            order.verify(channel).force(true);
        }
        try (var paths = Files.list(root.resolve(id.toString()))) {
            assertEquals(0, paths.count());
        }
    }

    @Test void startupOnlyRemovesUncommittedFiles() throws Exception {
        Path dir = Files.createDirectory(root.resolve(UUID.randomUUID().toString()));
        Path partial = Files.createFile(dir.resolve("award-1.part"));
        Path pending = Files.createFile(dir.resolve("1.reward"));
        Path isolated = Files.createFile(dir.resolve("2.reward.bad"));
        new RewardMailbox(root, msg -> fail(msg));
        assertFalse(Files.exists(partial));
        assertTrue(Files.exists(pending));
        assertTrue(Files.exists(isolated));
    }
}
