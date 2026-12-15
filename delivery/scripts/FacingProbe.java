// 只读诊断：用原版客户端自身的 FaceBakery 浮点运算求物品模型各面的 BakedQuad.direction()
// （顶点法线来源，见 VertexConsumer.putBulkData），不启动游戏、不写任何文件。
//
//   java -cp "<1.21.11 Mojang 映射合并 jar>:<客户端 libraries 下全部 jar>" FacingProbe.java <模型 json>...
//
// 输出每个元素每个面：原方向、旋转、FaceBakery 结果、四顶点算出的法线（float）。
import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import org.joml.Vector3f;
import org.joml.Vector3fc;

public class FacingProbe {
    static Vector3f vec(JsonArray a) {
        return new Vector3f(a.get(0).getAsFloat(), a.get(1).getAsFloat(), a.get(2).getAsFloat());
    }

    public static void main(String[] args) throws Exception {
        ClassLoader cl = FacingProbe.class.getClassLoader();
        Class<?> dirC = Class.forName("net.minecraft.core.Direction", true, cl);
        Class<?> axisC = Class.forName("net.minecraft.core.Direction$Axis", true, cl);
        Class<?> faceInfoC = Class.forName("net.minecraft.client.renderer.FaceInfo", true, cl);
        Class<?> vInfoC = Class.forName("net.minecraft.client.renderer.FaceInfo$VertexInfo", true, cl);
        Class<?> rotValC = Class.forName("net.minecraft.client.renderer.block.model.BlockElementRotation$RotationValue", true, cl);
        Class<?> singleC = Class.forName("net.minecraft.client.renderer.block.model.BlockElementRotation$SingleAxisRotation", true, cl);
        Class<?> berC = Class.forName("net.minecraft.client.renderer.block.model.BlockElementRotation", true, cl);
        Class<?> bakeryC = Class.forName("net.minecraft.client.renderer.block.model.FaceBakery", true, cl);
        Method byName = dirC.getMethod("byName", String.class);
        Method axisByName = axisC.getMethod("byName", String.class);
        Method fromFacing = faceInfoC.getMethod("fromFacing", dirC);
        Method vertexInfo = faceInfoC.getMethod("getVertexInfo", int.class);
        Method select = vInfoC.getMethod("select", Vector3fc.class, Vector3fc.class);
        Constructor<?> single = singleC.getConstructor(axisC, float.class);
        Constructor<?> ber = berC.getConstructor(Vector3fc.class, rotValC, boolean.class);
        Method transform = berC.getMethod("transform");
        Method rotateVertexBy = bakeryC.getDeclaredMethod("rotateVertexBy", Vector3f.class, Vector3fc.class, org.joml.Matrix4fc.class);
        rotateVertexBy.setAccessible(true);
        Method calculateFacing = bakeryC.getDeclaredMethod("calculateFacing", Vector3fc[].class);
        calculateFacing.setAccessible(true);

        for (String file : args) {
            JsonObject model = JsonParser.parseString(Files.readString(Path.of(file))).getAsJsonObject();
            System.out.println("# " + Path.of(file).getFileName());
            if (!model.has("elements")) continue;
            JsonArray elements = model.getAsJsonArray("elements");
            for (int ei = 0; ei < elements.size(); ei++) {
                JsonObject e = elements.get(ei).getAsJsonObject();
                Vector3f from = vec(e.getAsJsonArray("from")), to = vec(e.getAsJsonArray("to"));
                Object rot = null;
                String rs = "-";
                if (e.has("rotation")) {
                    JsonObject r = e.getAsJsonObject("rotation");
                    Vector3f origin = vec(r.getAsJsonArray("origin")).mul(0.0625f);
                    String axis = r.get("axis").getAsString();
                    float angle = r.get("angle").getAsFloat();
                    boolean rescale = r.has("rescale") && r.get("rescale").getAsBoolean();
                    rot = ber.newInstance(origin, single.newInstance(axisByName.invoke(null, axis), angle), rescale);
                    rs = axis + angle + (rescale ? "R" : "");
                }
                for (String face : e.getAsJsonObject("faces").keySet()) {
                    Object dir = byName.invoke(null, face);
                    Object info = fromFacing.invoke(null, dir);
                    Vector3fc[] pos = new Vector3fc[4];
                    for (int v = 0; v < 4; v++) {
                        Vector3f p = ((Vector3f) select.invoke(vertexInfo.invoke(info, v), from, to)).div(16.0f);
                        if (rot != null) rotateVertexBy.invoke(null, p, berC.getMethod("origin").invoke(rot), transform.invoke(rot));
                        pos[v] = p;
                    }
                    Object facing = calculateFacing.invoke(null, (Object) pos);
                    Vector3f n = new Vector3f();
                    org.joml.GeometryUtils.normal(pos[0], pos[1], pos[2], n);
                    System.out.printf("element %d %-5s rot %-8s -> %-5s normal (%.9f, %.9f, %.9f)%n", ei, face, rs, facing, n.x, n.y, n.z);
                }
            }
        }
    }
}
