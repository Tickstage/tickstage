package studio.combat.replay;

import studio.combat.model.Diagnostic;
import studio.combat.sim.Outcome;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** JSON shapes shared by the CLI and replays. */
public final class Reports {
    private Reports() {}

    public static Map<String, Object> outcome(Outcome o) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("winner", o.winner());
        m.put("reason", o.reason());
        m.put("durationTicks", o.durationTicks());
        m.put("durationSeconds", o.durationTicks() / 20.0);
        m.put("seed", o.seed());
        m.put("digest", o.digest());
        m.put("phases", o.phases());
        m.put("stats", o.stats());
        m.put("rejectionCount", o.rejectionCount());
        List<Object> rj = new ArrayList<>();
        for (Diagnostic d : o.rejections()) rj.add(d.toJson());
        m.put("rejections", rj);
        return m;
    }

    public static List<Object> diags(List<Diagnostic> ds, boolean errors) {
        List<Object> l = new ArrayList<>();
        for (Diagnostic d : ds) if (d.isError() == errors) l.add(d.toJson());
        return l;
    }
}
