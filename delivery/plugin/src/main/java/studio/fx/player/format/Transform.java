package studio.fx.player.format;

/** 展示实体变换：平移、左旋四元数 [x,y,z,w]、缩放（方块单位，相对锚点）。 */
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

    /** 平移的线性插值（与客户端一致；粒子挂点只需要平移）。 */
    public static double[] lerpTranslation(Transform a, Transform b, double u) {
        return new double[] {
            a.translation[0] + (b.translation[0] - a.translation[0]) * u,
            a.translation[1] + (b.translation[1] - a.translation[1]) * u,
            a.translation[2] + (b.translation[2] - a.translation[2]) * u,
        };
    }
}
