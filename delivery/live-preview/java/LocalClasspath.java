// Produce a compile-only classpath from the same local game and loader used by MC Pilot.
// Neither the remapped classes nor the original game belong in the observation mod.
import java.io.*;
import java.nio.file.*;
import java.util.jar.*;
import net.fabricmc.loader.impl.lib.mappingio.MappingReader;
import net.fabricmc.loader.impl.lib.mappingio.tree.MemoryMappingTree;
import net.fabricmc.loader.impl.lib.tinyremapper.*;

public class LocalClasspath {
    public static void main(String[] args) throws Exception {
        var tree = new MemoryMappingTree();
        try (var in = LocalClasspath.class.getResourceAsStream("/mappings/mappings.tiny")) {
            MappingReader.read(new InputStreamReader(in), tree);
        }
        var remapper = TinyRemapper.newRemapper((level, message) -> System.err.println(message))
                .withMappings(TinyUtils.createMappingProvider(tree, "official", "intermediary")).build();
        try (var out = new JarOutputStream(Files.newOutputStream(Path.of(args[1])))) {
            out.setLevel(1);
            var tag = remapper.createInputTag();
            remapper.readInputsAsync(tag, Path.of(args[0])).join();
            remapper.apply((name, bytes) -> {
                synchronized (out) {
                    try {
                        out.putNextEntry(new JarEntry(name + ".class"));
                        out.write(bytes);
                        out.closeEntry();
                    } catch (IOException e) {
                        throw new UncheckedIOException(e);
                    }
                }
            }, tag);
        } finally {
            remapper.finish();
        }
    }
}
