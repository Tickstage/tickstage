package studio.acceptance.mixin;

import java.io.IOException;
import java.util.Queue;
import net.minecraft.*;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
import studio.acceptance.Probe;
import static org.lwjgl.glfw.GLFW.*;

// Only present in the isolated client. Intermediary names are pinned to Java Edition 1.21.11.
@Mixin(class_1041.class)
abstract class HiddenWindow {
    @Inject(method="<init>", at=@At(value="INVOKE",
            target="Lorg/lwjgl/glfw/GLFW;glfwCreateWindow(IILjava/lang/CharSequence;JJ)J"))
    private void beforeWindow(CallbackInfo ci) {
        glfwWindowHint(GLFW_VISIBLE, GLFW_FALSE);
        glfwWindowHint(GLFW_FOCUSED, GLFW_FALSE);
        glfwWindowHint(GLFW_FOCUS_ON_SHOW, GLFW_FALSE);
        glfwWindowHint(GLFW_COCOA_RETINA_FRAMEBUFFER, GLFW_FALSE);
    }
}

@Mixin(class_312.class)
abstract class Mouse {
    @Inject(method="method_1612", at=@At("HEAD"), cancellable=true)
    private void noGrab(CallbackInfo ci) { ci.cancel(); }
}

@Mixin(class_310.class)
abstract class Client {
    @Inject(method="method_1523", at=@At("HEAD"))
    private void beforeFrame(CallbackInfo ci) { Probe.configure(); }
}

@Mixin(class_4184.class)
abstract class Camera {
    @Shadow protected abstract void method_19325(float yaw, float pitch);
    @Shadow protected abstract void method_19327(double x, double y, double z);

    @Inject(method="method_19321", at=@At("RETURN"))
    private void lock(CallbackInfo ci) {
        var shot = Probe.SHOT;
        method_19325(shot.yaw(), shot.pitch());
        method_19327(shot.eye()[0], shot.eye()[1], shot.eye()[2]);
    }
}

@Mixin(class_757.class)
abstract class FieldOfView {
    @Inject(method="method_3196", at=@At("RETURN"))
    private void observed(class_4184 camera, float partial, boolean world, CallbackInfoReturnable<Float> ci) {
        if (world) Probe.actualFov = ci.getReturnValueF();
    }
}

@Mixin(class_329.class)
abstract class TickMarker {
    @Inject(method="method_1758", at=@At("HEAD"), cancellable=true)
    private void overlay(class_2561 message, boolean color, CallbackInfo ci) {
        if (Probe.marker(message.getString())) ci.cancel();
    }
}

@Mixin(class_11980.class)
abstract class Packets {
    @Redirect(method="method_74449", at=@At(value="INVOKE", target="Ljava/util/Queue;isEmpty()Z"))
    private boolean untilBoundary(Queue<?> queue) {
        return Probe.queueDone(queue);
    }
}

@Mixin(class_9779.class_9781.class)
abstract class Clock {
    @Shadow private float field_51958; // delta ticks
    @Shadow private float field_51959; // delta residual
    @Shadow private long field_51962;  // last time

    @Inject(method="method_60639", at=@At("HEAD"), cancellable=true)
    private void advance(long now, CallbackInfoReturnable<Integer> ci) {
        if (!Probe.active()) return;
        int ticks = Probe.advance();
        float partial = Probe.partial();
        field_51958 = ticks + partial - field_51959;
        field_51959 = partial;
        field_51962 = now;
        ci.setReturnValue(ticks);
    }
}

@Mixin(class_276.class)
abstract class Framebuffer {
    @Inject(method="method_1237", at=@At("HEAD"))
    private void beforeBlit(CallbackInfo ci) throws IOException {
        Probe.present((class_276)(Object)this);
    }
}
