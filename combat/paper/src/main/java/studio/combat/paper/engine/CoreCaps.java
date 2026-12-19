package studio.combat.paper.engine;

import studio.combat.model.Vec3;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

public interface CoreCaps {
    boolean pose();

    boolean close();

    void submitPose(Object sim, int tick, String actorId, Vec3 pos, double yawDeg);

    void close(Object sim);

    default String describe() {
        return "submitPose=" + (pose() ? "yes" : "no") + ", close=" + (close() ? "yes" : "no");
    }

    static CoreCaps probe(Class<?> simClass) {
        MethodHandles.Lookup lookup = MethodHandles.publicLookup();
        MethodHandle pose = find(lookup, simClass, "submitPose", MethodType.methodType(void.class, int.class, String.class, Vec3.class, double.class));
        MethodHandle close = find(lookup, simClass, "close", MethodType.methodType(void.class));
        return new Reflective(pose, close);
    }

    private static MethodHandle find(MethodHandles.Lookup lookup, Class<?> c, String name, MethodType t) {
        try {
            return lookup.findVirtual(c, name, t);
        } catch (NoSuchMethodException | IllegalAccessException e) {
            return null;
        }
    }

    record Reflective(MethodHandle poseHandle, MethodHandle closeHandle) implements CoreCaps {
        @Override public boolean pose() { return poseHandle != null; }
        @Override public boolean close() { return closeHandle != null; }

        @Override
        public void submitPose(Object sim, int tick, String actorId, Vec3 pos, double yawDeg) {
            if (poseHandle == null) throw new UnsupportedOperationException("core has no Simulation.submitPose");
            try {
                poseHandle.invoke(sim, tick, actorId, pos, yawDeg);
            } catch (RuntimeException | Error e) {
                throw e;
            } catch (Throwable t) {
                throw new IllegalStateException(t);
            }
        }

        @Override
        public void close(Object sim) {
            if (closeHandle == null) return;
            try {
                closeHandle.invoke(sim);
            } catch (RuntimeException | Error e) {
                throw e;
            } catch (Throwable t) {
                throw new IllegalStateException(t);
            }
        }
    }
}
