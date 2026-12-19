package studio.combat.paper.engine;

import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

public final class Jobs {
    public interface Work<T> { T run() throws Exception; }

    public record Done<T>(long id, String what, T value, Throwable error, double ms) {}

    public static final class Busy extends RuntimeException {
        public Busy(String m) { super(m); }
    }

    private record Running(long id, String what, long startedNanos) {}

    private final ExecutorService worker;
    private final Executor main;
    private int maxPending;
    private final Map<String, Running> busy = new HashMap<>();
    private final Map<Long, Running> pending = new HashMap<>();
    private long seq;
    private long completed, failed;

    public Jobs(ExecutorService worker, Executor main, int maxPending) {
        this.worker = worker;
        this.main = main;
        this.maxPending = Math.max(1, maxPending);
    }

    public synchronized void maxPending(int limit) { maxPending = Math.max(1, limit); }

    public synchronized <T> long submit(String what, Collection<String> keys, Work<T> work, Consumer<Done<T>> done) {
        for (String k : keys) {
            Running r = busy.get(k);
            if (r != null) throw new Busy("已有后台作业 #" + r.id() + "（" + r.what() + "）占用 " + k + "，完成后会回执；请稍后再试");
        }
        if (pending.size() >= maxPending) throw new Busy("后台作业已满（" + pending.size() + "/" + maxPending + "），请稍后再试");
        long id = ++seq;
        Running run = new Running(id, what, System.nanoTime());
        List<String> ks = new ArrayList<>(keys);
        for (String k : ks) busy.put(k, run);
        pending.put(id, run);
        try {
            worker.execute(() -> {
                long t0 = System.nanoTime();
                T v = null;
                Throwable err = null;
                try {
                    v = work.run();
                } catch (Throwable e) {
                    err = e;
                }
                Done<T> d = new Done<>(id, what, v, err, (System.nanoTime() - t0) / 1e6);
                Runnable finish = () -> {
                    release(id, ks, d.error() == null);
                    done.accept(d);
                };
                try {
                    main.execute(finish);
                } catch (RuntimeException e) {
                    release(id, ks, d.error() == null);
                }
            });
        } catch (RejectedExecutionException e) {
            release(id, ks, false);
            throw new Busy("后台线程已停止，无法提交");
        }
        return id;
    }

    private synchronized void release(long id, List<String> keys, boolean ok) {
        if (pending.remove(id) == null) return;
        for (String k : keys) {
            Running r = busy.get(k);
            if (r != null && r.id() == id) busy.remove(k);
        }
        if (ok) completed++;
        else failed++;
    }

    public synchronized int pending() { return pending.size(); }

    public synchronized Map<String, Object> stats() {
        Map<String, Object> m = new java.util.LinkedHashMap<>();
        m.put("pending", pending.size());
        m.put("maxPending", maxPending);
        m.put("completed", completed);
        m.put("failed", failed);
        List<Object> run = new ArrayList<>();
        long now = System.nanoTime();
        for (Running r : pending.values()) run.add("#" + r.id() + " " + r.what() + " " + (now - r.startedNanos()) / 1_000_000 + "ms");
        m.put("running", run);
        return m;
    }

    public void shutdown(long waitMs) {
        worker.shutdownNow();
        try {
            worker.awaitTermination(waitMs, TimeUnit.MILLISECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}
