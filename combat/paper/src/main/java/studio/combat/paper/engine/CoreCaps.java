package studio.combat.paper.engine;

import studio.combat.model.Vec3;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

/**
 * 核心的可选能力。{@code Simulation.submitPose(int,String,Vec3,double)} 与 {@code Simulation.close()} 是核心计划新增的 API，
 * 本插件编译时的核心还没有，所以运行时按签名探测；缺失时如实报告，不做假实现。
 */
public interface CoreCaps {
    boolean pose();

    boolean close();

    /** 仅当 {@link #pose()} 为 true 时可调用；核心抛出的异常原样上抛。 */
    void submitPose(Object sim, int tick, String actorId, Vec3 pos, double yawDeg);

    /** 没有 close() 时什么也不做。 */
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
