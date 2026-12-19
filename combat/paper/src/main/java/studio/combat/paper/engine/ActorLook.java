package studio.combat.paper.engine;

import studio.combat.sim.ActorView;

import java.util.Locale;

public record ActorLook(String body, String head, String accent, double width, double height, int teamRgb, boolean boss, boolean summon,
                        String model, String role) {

    public ActorLook(String body, String head, String accent, double width, double height, int teamRgb, boolean boss, boolean summon) {
        this(body, head, accent, width, height, teamRgb, boss, summon, "", "");
    }

    public static ActorLook of(ActorView v) {
        String model = v.def().model() == null ? "" : v.def().model().toLowerCase(Locale.ROOT);
        String role = v.role() == null ? "" : v.role().toLowerCase(Locale.ROOT);
        boolean summon = v.owner() != null;
        boolean boss = role.equals("boss") || v.radius() >= 1.0;
        String[] m = palette(model, role, summon, boss);
        double r = v.radius();
        double width = Math.max(0.35, r * 1.5);
        double height = summon ? Math.max(0.5, r * 2.2) : Math.min(4.6, Math.max(1.2, r * 3.4));
        return new ActorLook(m[0], m[1], m[2], width, height, teamColor(v.team()), boss, summon,
                v.def().model() == null ? "" : v.def().model(), v.role() == null ? "" : v.role());
    }

    private static String[] palette(String model, String role, boolean summon, boolean boss) {
        if (has(model, role, "guardian", "warden")) return new String[]{"IRON_BLOCK", "POLISHED_ANDESITE", "LIGHT_BLUE_STAINED_GLASS"};
        if (has(model, role, "healer", "mender")) return new String[]{"WHITE_WOOL", "BIRCH_PLANKS", "SEA_LANTERN"};
        if (has(model, role, "starcaller", "star")) return new String[]{"BLUE_CONCRETE", "LAPIS_BLOCK", "GLOWSTONE"};
        if (has(model, role, "binder")) return new String[]{"GREEN_TERRACOTTA", "MOSS_BLOCK", "VERDANT_FROGLIGHT"};
        if (has(model, role, "lumen")) return new String[]{"PEARLESCENT_FROGLIGHT", "PEARLESCENT_FROGLIGHT", "END_ROD"};
        if (has(model, role, "shard", "wisp")) return new String[]{"PURPLE_STAINED_GLASS", "AMETHYST_BLOCK", "AMETHYST_CLUSTER"};
        if (has(model, role, "colossus", "prism")) return new String[]{"AMETHYST_BLOCK", "PURPUR_BLOCK", "BUDDING_AMETHYST"};
        if (has(model, role, "lamp", "lantern")) return new String[]{"YELLOW_TERRACOTTA", "OCHRE_FROGLIGHT", "LANTERN"};
        if (has(model, role, "thornwarden")) return new String[]{"DARK_OAK_PLANKS", "MOSSY_COBBLESTONE", "OAK_LEAVES"};
        if (has(model, role, "bramble", "totem")) return new String[]{"MANGROVE_ROOTS", "MOSS_BLOCK", "SWEET_BERRY_BUSH"};
        if (has(model, role, "thornling")) return new String[]{"MOSS_BLOCK", "OAK_LEAVES", "OAK_LEAVES"};
        if (has(model, role, "moth", "swarm")) return new String[]{"GRAY_WOOL", "LIGHT_GRAY_WOOL", "COBWEB"};
        if (boss) return new String[]{"CRYING_OBSIDIAN", "OBSIDIAN", "MAGMA_BLOCK"};
        if (summon) return new String[]{"SEA_LANTERN", "SEA_LANTERN", "END_ROD"};
        return new String[]{"WHITE_CONCRETE", "SMOOTH_STONE", "GLOWSTONE"};
    }

    private static boolean has(String model, String role, String... keys) {
        for (String k : keys) if (model.contains(k) || role.contains(k)) return true;
        return false;
    }

    public static int teamColor(String team) {
        if (team == null) return 0xFFFFFF;
        return switch (team) {
            case "party", "keepers" -> 0x55CCFF;
            case "colossus" -> 0xC060FF;
            case "bramble" -> 0x66CC44;
            case "moths" -> 0xBBBBBB;
            default -> {
                int h = 0;
                for (int k = 0; k < team.length(); k++) h = h * 31 + team.charAt(k);
                int[] pal = {0xFF8844, 0x44DDAA, 0xFFDD44, 0xFF55AA, 0x88AAFF};
                yield pal[Math.floorMod(h, pal.length)];
            }
        };
    }
}
