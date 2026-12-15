package studio.fx.player.runtime;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import studio.fx.player.format.Op;
import studio.fx.player.format.Playback;
import studio.fx.player.format.Transform;

/** 记录型执行端：把每次调用写成一行，供断言 tick 顺序与清理。 */
final class FakeBackend implements FxBackend {
    static final class H implements Handle {
        final String name;
        boolean alive = true;

        H(String name) {
            this.name = name;
        }
    }

    final List<String> log = new ArrayList<>();
    final List<H> handles = new ArrayList<>();
    final Set<String> failOn = new HashSet<>();
    int clock;

    private void call(String what) {
        log.add(clock + " " + what);
        for (String f : failOn) {
            if (what.startsWith(f)) {
                throw new IllegalStateException("注入故障: " + what);
            }
        }
    }

    long live() {
        return handles.stream().filter(h -> h.alive).count();
    }

    @Override
    public Handle spawn(EffectInstance owner, Playback.EntitySpec spec, String model, Transform initial, AnchorPose pose, boolean followYaw) {
        H h = new H(owner.id().toString().substring(0, 8) + ":" + spec.id());
        call("spawn " + spec.id() + " " + model);
        handles.add(h);
        return h;
    }

    @Override
    public void setModel(Handle h, String model) {
        call("model " + ((H) h).name.split(":")[1] + " " + model);
    }

    @Override
    public void setTransform(Handle h, Transform target, int duration) {
        call("transform " + ((H) h).name.split(":")[1] + " " + duration);
    }

    @Override
    public void moveTo(Handle h, AnchorPose pose, boolean followYaw) {
        call(String.format(Locale.ROOT, "move %s %.1f %.1f %.1f %.0f", ((H) h).name.split(":")[1], pose.x(), pose.y(), pose.z(), pose.yaw()));
    }

    @Override
    public boolean isAlive(Handle h) {
        return ((H) h).alive;
    }

    @Override
    public void remove(Handle h) {
        H x = (H) h;
        call("remove " + x.name.split(":")[1]);
        x.alive = false;
    }

    @Override
    public void particle(AnchorPose pose, Op.Particle op, double[] w) {
        call(String.format(Locale.ROOT, "particle %s %.3f %.3f %.3f", op.particle(), w[0], w[1], w[2]));
    }

    @Override
    public void sound(AnchorPose pose, Op.Sound op, double[] w) {
        call("sound " + op.sound());
    }
}
