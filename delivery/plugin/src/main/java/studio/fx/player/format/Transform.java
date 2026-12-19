package studio.fx.player.format;

public record Transform(double[] translation, double[] rotation, double[] scale) {
    public Transform {
        translation = translation.clone();
        rotation = rotation.clone();
        scale = scale.clone();
    }

    @Override
    public double[] translation() {
        return translation.clone();
    }

    @Override
    public double[] rotation() {
        return rotation.clone();
    }

    @Override
    public double[] scale() {
        return scale.clone();
    }

    public double tx() { return translation[0]; }
    public double ty() { return translation[1]; }
    public double tz() { return translation[2]; }

    public static double[] lerpTranslation(Transform a, Transform b, double u) {
        return new double[] {
            a.translation[0] + (b.translation[0] - a.translation[0]) * u,
            a.translation[1] + (b.translation[1] - a.translation[1]) * u,
            a.translation[2] + (b.translation[2] - a.translation[2]) * u,
        };
    }
}
