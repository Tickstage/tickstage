package studio.combat.ai.json;

/** 可序列化为 JSON 树（Map/List/基础类型）的对象。 */
public interface JsonWritable {
    Object toJson();
}
