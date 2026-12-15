package studio.acceptance;

import com.google.gson.Gson;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.ByteBuffer;
import java.nio.file.*;
import java.util.LinkedHashMap;
import java.util.Queue;
import java.util.concurrent.locks.LockSupport;
import net.minecraft.class_10868; // GlTexture
import net.minecraft.class_155;   // SharedConstants
import net.minecraft.class_276;   // RenderTarget
import net.minecraft.class_310;   // Minecraft
import net.minecraft.class_4063;  // CloudStatus
import net.minecraft.class_4066;  // ParticleStatus
import org.lwjgl.BufferUtils;
import static org.lwjgl.opengl.GL11.*;

/**
 * Render-thread observer for the private 1.21.11 Fabric client. No networking of its own.
 * A Paper end-of-tick message delimits each group of vanilla packets. The normal client
 * ticks once per group. Extra requested views within a tick render without advancing it.
 */
public final class Probe {
    public record Shot(String runId, double[] eye, float yaw, float pitch, int fov, double gamma,
                       int time, int[] size, double[] ticks) {}
    private static final Gson JSON = new Gson();
    public static final Shot SHOT = load();
    public static float actualFov = Float.NaN;
    private static boolean configured, synchronizedClock, boundary, sample;
    private static int warmup, start, server, index;
    private static long deadline;
    private static float fraction;
    // A display takes the previous rendered pose as its next interpolation origin.
    // Rendering only at partial=0 drops the end of every one-tick transition.
    // Keep a fixed 60 Hz presentation cadence, even between requested frames.
    private static final int PRESENTATIONS = 3;
    private static ByteBuffer pixels;

    private static Shot load() {
        try {
            return JSON.fromJson(Files.readString(Path.of("shot.json")), Shot.class);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    private static void require(boolean condition, String message) {
        if (!condition) throw new IllegalStateException(message);
    }

    // Called once per game frame. Wait for world entry and the loading overlay to finish.
    public static void configure() {
        var mc = class_310.method_1551();
        if (mc.field_1687 == null || mc.field_1724 == null || mc.field_1755 != null
                || mc.method_18506() != null) return;
        var options = mc.field_1690;
        if (!configured) {
            options.field_1842 = true; // F1
            options.method_41808().method_41748(SHOT.fov);
            options.method_42473().method_41748(SHOT.gamma);
            options.method_42454().method_41748(0.0); // FOV effects
            options.method_42448().method_41748(false); // view bobbing
            options.method_42475().method_41748(class_4066.field_18197);
            options.method_42528().method_41748(class_4063.field_18162);
            configured = true;
        }
        // The client's FOV still eases toward the configured value on world entry.
        // Require a stable camera before asking the server to start, not a wider tolerance.
        if (warmup < 60 && (mc.field_1687.method_8532() % 24000 != SHOT.time
                || !(Math.abs(actualFov - SHOT.fov) < 1e-4))) warmup = 0;
        else if (warmup < 60 && ++warmup == 60) {
            try {
                require(mc.method_1520().method_29210().contains("file/tickstage.zip"), "Pack not selected");
                Files.writeString(Path.of("ready"), SHOT.runId);
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }
    }

    public static boolean marker(String message) {
        String prefix = "ts/" + SHOT.runId + "/";
        if (!message.startsWith(prefix)) return false;
        var fields = message.substring(prefix.length()).split("/");
        int first = Integer.parseInt(fields[0]), now = Integer.parseInt(fields[1]);
        require(synchronizedClock ? first == start && now == server + 1 : now == first - 3,
                "Missing or duplicate Paper tick");
        start = first;
        server = now;
        synchronizedClock = boundary = true;
        return true;
    }

    public static boolean active() { return synchronizedClock; }
    public static float partial() { return fraction; }

    public static int advance() {
        double requested = SHOT.ticks[index];
        int age = server - start;
        boolean subframe = Math.floor(requested) == age;
        float next = subframe ? (float) (requested % 1) : 1;
        if (age >= 0) {
            for (int i = 1; i < PRESENTATIONS; ++i) {
                float phase = i / (float) PRESENTATIONS;
                if (fraction < phase && phase < next) {
                    boundary = true;
                    sample = false;
                    fraction = phase;
                    return 0;
                }
            }
        }
        boundary = subframe;
        fraction = subframe ? next : 0;
        sample = subframe || requested == age + 1;
        deadline = System.nanoTime() + 3_000_000_000L;
        return subframe ? 0 : 1;
    }

    public static boolean queueDone(Queue<?> queue) {
        if (!synchronizedClock) return queue.isEmpty();
        if (boundary) return true;
        while (queue.isEmpty()) {
            require(System.nanoTime() < deadline, "Timed out waiting for Paper tick");
            LockSupport.parkNanos(250_000);
        }
        return false;
    }

    public static void present(class_276 target) throws IOException {
        if (!synchronizedClock || !sample) return;
        var mc = class_310.method_1551();
        if (target != mc.method_1522()) return;
        require(boundary && server - start == Math.floor(SHOT.ticks[index]), "Missing tick boundary");
        require(mc.field_1755 == null && mc.method_18506() == null && mc.field_1687 != null,
                "Screen or overlay obscures the world");
        var camera = mc.field_1773.method_19418();
        var pos = camera.method_71156();
        int w = target.field_1482, h = target.field_1481;
        require(w == SHOT.size[0] && h == SHOT.size[1], "Native framebuffer dimensions changed: "+w+"x"+h);
        var info = new LinkedHashMap<String, Object>();
        info.put("runId", SHOT.runId);
        info.put("minecraft", class_155.method_16673().comp_4024());
        info.put("tick", SHOT.ticks[index]);
        info.put("serverTick", server);
        info.put("startTick", start);
        info.put("clientGameTime", mc.field_1687.method_75260());
        info.put("partialTick", camera.method_55437());
        info.put("presentationsPerTick", PRESENTATIONS);
        info.put("time", mc.field_1687.method_8532() % 24000);
        info.put("clear", !mc.field_1687.method_8419() && !mc.field_1687.method_8546());
        info.put("eye", new double[]{pos.field_1352, pos.field_1351, pos.field_1350});
        info.put("yaw", camera.method_19330());
        info.put("pitch", camera.method_19329());
        info.put("fov", actualFov);
        info.put("gamma", mc.field_1690.method_42473().method_41753());
        info.put("hudHidden", mc.field_1690.field_1842);
        info.put("particles", mc.field_1690.method_42475().method_41753().name());
        info.put("clouds", mc.field_1690.method_42528().method_41753().name());
        info.put("renderDistance", mc.field_1690.method_42503().method_41753());
        info.put("packs", mc.method_1520().method_29210());
        info.put("size", new int[]{w, h});
        info.put("renderer", glGetString(GL_RENDERER));
        info.put("glVersion", glGetString(GL_VERSION));

        // Main color attachment, directly before presentation. No desktop or video frames.
        if (pixels == null) pixels = BufferUtils.createByteBuffer(w * h * 4);
        pixels.clear();
        int previous = glGetInteger(GL_TEXTURE_BINDING_2D);
        try {
            glBindTexture(GL_TEXTURE_2D, ((class_10868) target.method_30277()).method_68427());
            glGetTexImage(GL_TEXTURE_2D, 0, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
            require(glGetError() == GL_NO_ERROR, "OpenGL framebuffer read failed");
        } finally {
            glBindTexture(GL_TEXTURE_2D, previous);
        }
        try (var channel = Files.newByteChannel(Path.of(index + ".rgba"),
                StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE)) {
            while (pixels.hasRemaining()) channel.write(pixels);
        }
        var tmp = Path.of(index + ".part");
        Files.writeString(tmp, JSON.toJson(info));
        Files.move(tmp, Path.of(index + ".json"), StandardCopyOption.ATOMIC_MOVE);
        sample = false;
        if (++index == SHOT.ticks.length) synchronizedClock = false;
    }
}
