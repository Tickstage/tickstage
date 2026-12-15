package studio.combat.ai.geom;

import java.util.List;
import java.util.Map;
import studio.combat.ai.json.J;
import studio.combat.ai.json.JsonException;

/**
 * 公开静态地形：XZ 平面网格，格 (i,k) 覆盖 x∈[i,i+1), z∈[k,k+1)，地面高度 groundY。
 * 字符：'.' 地面，'#' 墙（挡路挡视线），'o' 晶柱（挡路挡视线），',' 碎晶（挡路不挡视线）。
 * rows[0] 对应 k=0（z 最小的一行）。
 */
public final class GridMap {
    private final int width;
    private final int depth;
    private final double groundY;
    private final boolean[] solid;
    private final boolean[] opaque;
    private final List<String> rows;

    public GridMap(List<String> rows, double groundY) {
        if (rows.isEmpty()) throw new JsonException("map.rows is empty");
        this.depth = rows.size();
        this.width = rows.get(0).length();
        if (width == 0 || width > 512 || depth > 512) throw new JsonException("map size must be 1..512");
        this.groundY = groundY;
        this.rows = List.copyOf(rows);
        this.solid = new boolean[width * depth];
        this.opaque = new boolean[width * depth];
        for (int k = 0; k < depth; k++) {
            String row = rows.get(k);
            if (row.length() != width) throw new JsonException("map row " + k + " width " + row.length() + " != " + width);
            for (int i = 0; i < width; i++) {
                char c = row.charAt(i);
                int idx = k * width + i;
                switch (c) {
                    case '.' -> {}
                    case '#', 'o' -> { solid[idx] = true; opaque[idx] = true; }
                    case ',' -> solid[idx] = true;
                    default -> throw new JsonException("map row " + k + ": unknown cell '" + c + "'");
                }
            }
        }
    }

    public static GridMap fromJson(Map<String, Object> m) {
        return new GridMap(J.strings(m, "rows"), J.num(m, "groundY", 0));
    }

    public Map<String, Object> toJson() {
        return J.map("groundY", groundY, "rows", rows);
    }

    public int width() { return width; }
    public int depth() { return depth; }
    public double groundY() { return groundY; }

    public boolean inBounds(int i, int k) { return i >= 0 && k >= 0 && i < width && k < depth; }

    public boolean walkable(int i, int k) { return inBounds(i, k) && !solid[k * width + i]; }

    public boolean blocksSight(int i, int k) { return !inBounds(i, k) || opaque[k * width + i]; }

    public int cellX(double x) { return (int) Math.floor(x); }
    public int cellZ(double z) { return (int) Math.floor(z); }

    public int index(int i, int k) { return k * width + i; }

    public Vec3 center(int i, int k) { return new Vec3(i + 0.5, groundY, k + 0.5); }

    public boolean walkableAt(Vec3 p) { return walkable(cellX(p.x()), cellZ(p.z())); }

    /** 视线检测：沿 XZ 线段做网格遍历（Amanatides-Woo），起止格自身不算遮挡。 */
    public boolean lineOfSight(Vec3 a, Vec3 b) {
        return traverse(a, b, true);
    }

    /** 直线可走：线段经过的所有格都可走（用于路径拉直）。 */
    public boolean straightWalkable(Vec3 a, Vec3 b) {
        if (!traverse(a, b, false)) return false;
        // 线段两侧各偏移一点再测，避免擦角穿墙
        double dx = b.x() - a.x(), dz = b.z() - a.z();
        double len = StrictMath.sqrt(dx * dx + dz * dz);
        if (len < 1e-9) return true;
        double ox = -dz / len * 0.3, oz = dx / len * 0.3;
        Vec3 off = new Vec3(ox, 0, oz);
        return traverse(a.add(off), b.add(off), false) && traverse(a.sub(off), b.sub(off), false);
    }

    private boolean traverse(Vec3 a, Vec3 b, boolean sight) {
        int i = cellX(a.x()), k = cellZ(a.z());
        int ti = cellX(b.x()), tk = cellZ(b.z());
        double dx = b.x() - a.x(), dz = b.z() - a.z();
        int stepI = dx > 0 ? 1 : (dx < 0 ? -1 : 0);
        int stepK = dz > 0 ? 1 : (dz < 0 ? -1 : 0);
        double tMaxX = stepI == 0 ? Double.POSITIVE_INFINITY
                : ((stepI > 0 ? (i + 1 - a.x()) : (a.x() - i)) / Math.abs(dx));
        double tMaxZ = stepK == 0 ? Double.POSITIVE_INFINITY
                : ((stepK > 0 ? (k + 1 - a.z()) : (a.z() - k)) / Math.abs(dz));
        double tDeltaX = stepI == 0 ? Double.POSITIVE_INFINITY : 1.0 / Math.abs(dx);
        double tDeltaZ = stepK == 0 ? Double.POSITIVE_INFINITY : 1.0 / Math.abs(dz);
        int guard = 0;
        while (!(i == ti && k == tk)) {
            if (++guard > 4 * (width + depth)) return false;
            if (tMaxX < tMaxZ) { tMaxX += tDeltaX; i += stepI; }
            else if (tMaxZ < tMaxX) { tMaxZ += tDeltaZ; k += stepK; }
            else {
                // 恰好穿过格点：两个相邻格都要检查
                if (sight ? (blocksSight(i + stepI, k) && blocksSight(i, k + stepK))
                          : (!walkable(i + stepI, k) || !walkable(i, k + stepK))) return false;
                tMaxX += tDeltaX; tMaxZ += tDeltaZ; i += stepI; k += stepK;
            }
            boolean isEnd = i == ti && k == tk;
            if (sight) {
                if (!isEnd && blocksSight(i, k)) return false;
            } else if (!walkable(i, k)) {
                return false;
            }
        }
        return true;
    }
}
