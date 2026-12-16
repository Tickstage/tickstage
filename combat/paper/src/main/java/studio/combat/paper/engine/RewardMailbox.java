package studio.combat.paper.engine;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.LinkedHashSet;
import java.util.Set;
import java.util.UUID;
import java.util.function.Consumer;

/** 每次结算只入库一次，领取端将收据和背包一起保存后，才删除待领文件。 */
public final class RewardMailbox {
    public interface Recipient {
        String receipts();
        void deposit(int xp, byte[] stacks);
        void saveReceipts(String receipts);
    }

    // 每条 UUID.reward 连同换行占 44 字节，整个字符串须能写入 NBT。
    private static final int RECEIPT_LIMIT = 1024;
    private final Path root;
    private final Consumer<String> warn;

    public RewardMailbox(Path root, Consumer<String> warn) {
        this.root = root;
        this.warn = warn;
        if (!Files.isDirectory(root)) return;
        try (var files = Files.find(root, 2, (p, a) -> a.isRegularFile() && p.getFileName().toString().endsWith(".part"))) {
            files.forEach(p -> {
                try { Files.deleteIfExists(p); }
                catch (IOException e) { warn.accept("清理未提交奖励失败 " + p + " " + e); }
            });
        } catch (IOException | RuntimeException e) {
            warn.accept("扫描未提交奖励失败 " + e);
        }
    }

    public void enqueue(UUID id, int xp, byte[] stacks) throws IOException {
        Path dir = Files.createDirectories(root.resolve(id.toString()));
        Path tmp = Files.createTempFile(dir, "award-", ".part");
        try {
            ByteBuffer data = ByteBuffer.allocate(4 + stacks.length).putInt(xp).put(stacks).flip();
            try (FileChannel file = FileChannel.open(tmp, StandardOpenOption.WRITE)) {
                while (data.hasRemaining()) file.write(data);
                file.force(true);
            }
            Files.move(tmp, dir.resolve(UUID.randomUUID() + ".reward"), StandardCopyOption.ATOMIC_MOVE);
        } finally {
            Files.deleteIfExists(tmp);
        }
    }

    public int claim(UUID id, Recipient player) throws IOException {
        Path dir = root.resolve(id.toString());
        if (!Files.isDirectory(dir)) return 0;
        int delivered = 0;
        // 旧版保存的单个文件名也是合法的单行收据。
        String saved = player.receipts();
        var receipts = new LinkedHashSet<String>();
        if (saved != null) saved.lines().forEach(receipts::add);
        var alreadyClaimed = Set.copyOf(receipts);
        try (var paths = Files.list(dir)) {
            var pending = paths.filter(p -> p.getFileName().toString().endsWith(".reward")).sorted().toList();
            for (Path file : pending) {
                String receipt = file.getFileName().toString();
                try {
                    if (!alreadyClaimed.contains(receipt)) {
                        ByteBuffer payload = ByteBuffer.wrap(Files.readAllBytes(file));
                        int xp = payload.getInt();
                        byte[] stacks = new byte[payload.remaining()];
                        payload.get(stacks);
                        player.deposit(xp, stacks);
                        receipts.add(receipt);
                        while (receipts.size() > RECEIPT_LIMIT) receipts.removeFirst();
                        player.saveReceipts(String.join("\n", receipts));
                        delivered++;
                    }
                    Files.delete(file);
                } catch (IOException | RuntimeException e) {
                    warn.accept("待发奖励处理失败 " + id + " " + receipt + " " + e);
                    try { Files.move(file, file.resolveSibling(receipt + ".bad")); }
                    catch (IOException ex) { warn.accept("隔离奖励失败 " + file + " " + ex); }
                }
            }
        }
        return delivered;
    }
}
