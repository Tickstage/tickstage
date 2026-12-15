package studio.fx.player.format;

import java.util.List;

public final class PlaybackException extends Exception {
    private final List<Issue> issues;

    public PlaybackException(List<Issue> issues) {
        super(issues.size() + " 个问题，首个：" + (issues.isEmpty() ? "-" : issues.get(0)));
        this.issues = List.copyOf(issues);
    }

    public List<Issue> issues() {
        return issues;
    }
}
