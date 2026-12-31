package com.crabaret.hub;

import android.content.Context;
import android.os.*;
import java.util.concurrent.CancellationException;
import org.json.*;

/**
 * Converts what somebody is watching now, for modules that ask for it (module.json, "live"). The module says "@live" when there is
 * something new to ask for. Films that are prepared in advance wait meanwhile: the chip belongs to the viewer.
 */
final class Live implements Runnable {
    private final Hub hub;
    private final Object bell = new Object();
    private volatile boolean ended, rung;
    private volatile Module caller;
    private volatile JSONObject now;

    Live(Hub hub) { this.hub = hub; new Thread(this, "live").start(); }
    /** @param m who has called, or null when any module has started or stopped */
    void ring(Module m) { synchronized (bell) { if (m != null) caller = m; rung = true; bell.notifyAll(); } }
    void end() { synchronized (bell) { ended = true; bell.notifyAll(); } }

    /** Asks the module again if it has called. Keeps the last answer if it cannot be reached for a moment. */
    private void look() {
        if (!rung) return;
        rung = false;
        Module m = caller;
        JSONObject j = null;
        if (m != null && m.running()) try { Object o = new JSONTokener(m.ask("GET", "/_module/live", null)).nextValue(); if (o instanceof JSONObject) j = (JSONObject) o; } catch (Exception e) { m.add("cannot ask what is being watched: " + e.getMessage()); }
        boolean was = hub.watched;
        now = j;
        hub.watched = j != null;
        if (was != hub.watched) hub.ring();
    }
    @Override public void run() {
        android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_DISPLAY);
        long done = -1;
        while (!ended) {
            look();
            JSONObject j = now;
            if (j == null || !j.optBoolean("busy") || j.optLong("run") == done) { synchronized (bell) { if (!rung && !ended) try { bell.wait(); } catch (InterruptedException e) { ended = true; } } continue; }
            done = j.optLong("run");
            work(caller, j, done);
        }
        hub.watched = false;
    }
    private void work(Module m, JSONObject job, long run) {
        JSONObject said = new JSONObject();
        // The picture and the sound hand over their pieces one at a time. Not the lock of stop(), which must not wait for this.
        Object handing = new Object();
        try {
            LiveConverter.Watch w = new LiveConverter.Watch() {
                // Two threads ask, one of them for the sound
                @Override public synchronized boolean stop() { look(); JSONObject j = now; return ended || !m.running() || j == null || j.optLong("run") != run; }
                @Override public int until() { JSONObject j = now; return j == null ? -1 : j.optInt("until"); }
                @Override public void rest() throws InterruptedException { synchronized (bell) { if (!rung && !ended) bell.wait(500); } }
                @Override public void take(String name, byte[] piece) throws java.io.IOException { synchronized (handing) { m.give("/_module/live/" + run + "/" + name, piece); } }
            };
            LiveConverter c = new LiveConverter(job, w);
            try {
                c.run();
                said.put("report", c.report);
            } catch (CancellationException e) { said.put("report", ""); } catch (Converter.Refused e) { said.put("error", e.getMessage()).put("final", true).put("sound", e.sound).put("seen", e.seen); } catch (Exception e) {
                if (w.stop()) return;
                said.put("error", e.getMessage() == null ? e.toString() : e.getMessage());
            }
            m.ask("POST", "/_module/live/" + run, said.toString());
        } catch (Exception e) { if (m.running()) m.add("cannot report about the film that is watched: " + e.getMessage()); }
    }
}
