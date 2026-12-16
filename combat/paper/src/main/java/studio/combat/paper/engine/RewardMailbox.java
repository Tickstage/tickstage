package studio.combat.paper.engine;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.UUID;

/** 每次结算只入库一次，领取端将收据和背包一起保存后，才删除待领文件。 */
public final class RewardMailbox {
    public interface Recipient {
        String lastReceipt();
        void deposit(int xp, byte[] stacks);
        void saveReceipt(String receipt);
    }

    private final Path root;

    public RewardMailbox(Path root) { this.root = root; }

    public void enqueue(UUID id, int xp, byte[] stacks) throws IOException {
        Path dir = Files.createDirectories(root.resolve(id.toString()));
        Path tmp = Files.createTempFile(dir, "award-", ".part");
        try {
            Files.write(tmp, ByteBuffer.allocate(4 + stacks.length).putInt(xp).put(stacks).array());
            Files.move(tmp, dir.resolve(UUID.randomUUID() + ".reward"), StandardCopyOption.ATOMIC_MOVE);
        } finally {
            Files.deleteIfExists(tmp);
        }
    }

    public int claim(UUID id, Recipient player) throws IOException {
        Path dir = root.resolve(id.toString());
        if (!Files.isDirectory(dir)) return 0;
        int delivered = 0;
        try (var paths = Files.list(dir)) {
            var pending = paths.filter(p -> p.getFileName().toString().endsWith(".reward")).sorted().toList();
            // 先确认上次已入背包但尚未删除的文件，避免新收据覆盖它。
            String previous = player.lastReceipt();
            for (Path file : pending) if (file.getFileName().toString().equals(previous)) Files.delete(file);
            for (Path file : pending) {
                String receipt = file.getFileName().toString();
                if (receipt.equals(previous)) continue;
                ByteBuffer payload = ByteBuffer.wrap(Files.readAllBytes(file));
                int xp = payload.getInt();
                byte[] stacks = new byte[payload.remaining()];
                payload.get(stacks);
                player.deposit(xp, stacks);
                player.saveReceipt(receipt);
                Files.delete(file);
                delivered++;
            }
        }
        return delivered;
    }
}
