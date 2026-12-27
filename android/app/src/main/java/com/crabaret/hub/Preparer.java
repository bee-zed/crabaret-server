package com.crabaret.hub;

import android.content.*;
import android.os.*;
import java.util.concurrent.CancellationException;
import org.json.*;

/**
 * Converts films for modules that ask for it (module.json, "convert"), one at a time, and only while the phone is on its charger and cool.
 * What to convert is the module's choice; the chip, the heat and the charger are looked after here.
 */
final class Preparer implements Runnable {
    /** Tenths of a degree. Converting stops this far below the heat limit, at which the servers themselves are paused, and goes on a little lower still. */
    private static final int EARLIER = 50, COOLER = 30;
    private int lastLimit;
    private final Context c;
    private final Hub hub;
    private final Object bell = new Object();
    private volatile boolean ended, rung;
    private boolean cooling;
    private long looked;
    private String why = "";

    Preparer(Context c, Hub hub) { this.c = c; this.hub = hub; new Thread(this, "preparer").start(); }
    /** Something has changed: the charger, a setting, a module */
    void ring() { synchronized (bell) { rung = true; looked = 0; bell.notifyAll(); } }
    void end() { ended = true; ring(); }

    private void rest(long ms) {
        synchronized (bell) {
            if (!rung) try { if (ms > 0) bell.wait(ms); else bell.wait(); } catch (InterruptedException e) { ended = true; }
            rung = false;
        }
    }
    static boolean asked(Module m) { String k = m.about.optString("convert"); return !k.isEmpty() && m.settings().optBoolean(k); }
    /** Why nothing may be converted now, or empty */
    private String hindrance() {
        Intent i = c.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (i == null || i.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) == 0) return "Waiting for the charger";
        if (!hub.held.isEmpty()) return hub.held;
        if (hub.watched) return "Waiting until a film has been watched";
        int heat = i.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0);
        // Without a heat limit the owner does not trust this reading, and only the phone's own warning counts
        int limit = hub.heatLimit() * 10;
        // A new limit counts as it is, also while waiting under the old one
        if (limit != lastLimit) { cooling = false; lastLimit = limit; }
        cooling = limit > 0 && heat >= limit - EARLIER - (cooling ? COOLER : 0) || Build.VERSION.SDK_INT >= 29 && c.getSystemService(PowerManager.class).getCurrentThermalStatus() >= PowerManager.THERMAL_STATUS_MODERATE;
        return cooling ? "Letting the phone cool down" : "";
    }
    private Module at;
    private String told = "";
    /** For the app's own screen, and for the module, whose settings page shows it too */
    private void show(String name, int percent, String reason) { hub.converting = new Object[] {name, percent, reason}; tell(name, percent, reason); }
    private void tell(String name, int percent, String reason) {
        String now = name + percent + reason;
        if (at == null || now.equals(told)) return;
        told = now;
        try { at.ask("POST", "/_module/convert/now", reason == null ? "null" : new JSONObject().put("name", name).put("percent", percent).put("why", reason).toString()); } catch (Exception e) { told = ""; }
    }
    private void quiet() { hub.converting = null; tell("", 0, null); }

    @Override public void run() {
        // Films people are watching come first
        android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_BACKGROUND);
        while (!ended) {
            Module m = null;
            for (Module x : hub.modules) if (x.running() && asked(x)) { m = x; break; }
            if (m != at) { at = m; told = ""; }
            if (m == null) { hub.converting = null; rest(0); continue; }
            why = hindrance();
            // Off the charger the bell rings when it is back, so nothing runs until then
            if (!why.isEmpty()) { show("", 0, why); rest(cooling ? 30_000 : 0); continue; }
            JSONObject job = null;
            try { Object o = new JSONTokener(m.ask("GET", "/_module/convert/next", null)).nextValue(); if (o instanceof JSONObject) job = (JSONObject) o; } catch (Exception e) { m.add("cannot ask what to convert: " + e.getMessage()); }
            // Perhaps the module is still looking through its folders. This runs on the charger only.
            if (job == null) { quiet(); rest(120_000); continue; }
            work(m, job);
        }
        hub.converting = null;
    }
    private void work(Module m, JSONObject job) {
        String name = job.optString("name");
        show(name, 0, "");
        looked = SystemClock.elapsedRealtime();
        Converter.Watch w = new Converter.Watch() {
            private String now = "";
            @Override public boolean stop() {
                if (ended || !m.running()) return true;
                if (SystemClock.elapsedRealtime() - looked > 10_000) { looked = SystemClock.elapsedRealtime(); now = asked(m) ? hindrance() : "off"; }
                return !now.isEmpty();
            }
            @Override public void at(double part) { show(name, (int) (part * 100), ""); }
        };
        JSONObject said = new JSONObject();
        try {
            Converter x = new Converter(job, w);
            try {
                x.run();
                said.put("done", true).put("report", x.report);
            } catch (CancellationException e) { return; } catch (Converter.Refused e) { said.put("error", e.getMessage()).put("final", true).put("sound", e.sound).put("seen", e.seen); } catch (Exception e) {
                // A server that is being stopped is not the film's fault
                if (w.stop()) return;
                said.put("error", e.getMessage() == null ? e.toString() : e.getMessage());
            }
            m.ask("POST", "/_module/convert/" + job.getString("id"), said.toString());
            if (!said.has("done") && !said.has("final")) rest(60_000);
        } catch (Exception e) { m.add("cannot report about " + name + ": " + e.getMessage()); rest(60_000); }
    }
}
