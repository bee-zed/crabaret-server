package com.crabaret.hub;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;
import android.os.SystemClock;
import java.io.*;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.*;
import java.util.concurrent.TimeUnit;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;
import org.json.*;

/**
 * One server program and its life: settings, start, watch, restart after a failure, stop.
 * Everything specific to a module comes from its module.json, so a new module needs no new code here.
 */
final class Module {
    private static final int[] WAIT = {2, 5, 15, 60, 300};
    final String id;
    final JSONObject about;
    private final Context c;
    private final File home;
    private final SharedPreferences prefs;
    private final ArrayDeque<String> log = new ArrayDeque<>();
    private Process process;
    private Thread keeper;
    private volatile boolean run;
    private volatile String token = "";
    private volatile int runningPort;
    /** stopped, starting, running, waiting (will try again), failed (needs the owner) */
    private volatile String state = "stopped";
    private volatile String problem = "";
    private volatile long since;

    Module(Context c, String id) throws IOException, JSONException {
        this.c = c;
        this.id = id;
        about = new JSONObject(new String(Hub.read(c.getAssets().open("modules/" + id + "/module.json")), StandardCharsets.UTF_8));
        home = new File(c.getFilesDir(), "modules/" + id);
        prefs = c.getSharedPreferences("module-" + id, 0);
    }

    // settings

    /** The settings file is the only place where they live, because the module changes them too. */
    synchronized JSONObject settings() {
        try {
            JSONObject o;
            File f = new File(home, "config.json");
            // Before the first start, and for versions that kept them elsewhere
            try { o = new JSONObject(new String(Hub.read(new FileInputStream(f)), StandardCharsets.UTF_8)); } catch (IOException | JSONException e) { o = new JSONObject(prefs.getString("settings", "{}")); }
            JSONArray all = about.getJSONArray("settings");
            // Some defaults have changed. Modules that were used before keep the old ones.
            boolean used = f.exists() || prefs.contains("settings") || new File(home, "data/server.db").exists();
            for (int i = 0; i < all.length(); i++) {
                JSONObject s = all.getJSONObject(i);
                if (!o.has(s.getString("key"))) o.put(s.getString("key"), "{device}".equals(s.opt("default")) ? Build.MODEL : s.get(used && s.has("defaultBefore") ? "defaultBefore" : "default"));
            }
            return o;
        } catch (JSONException e) { throw new IllegalStateException(e); }
    }
    /** Keeps known settings only. Returns whether a restart is needed for them to count. */
    synchronized boolean save(JSONObject in) throws JSONException, IOException {
        JSONObject now = settings();
        boolean restart = false;
        JSONArray all = about.getJSONArray("settings");
        for (int i = 0; i < all.length(); i++) {
            JSONObject s = all.getJSONObject(i);
            String k = s.getString("key");
            if (!in.has(k)) continue;
            Object v = in.get(k);
            switch (s.getString("type")) {
                case "number":
                    int n = in.getInt(k);
                    if (n < s.optInt("min", Integer.MIN_VALUE) || n > s.optInt("max", Integer.MAX_VALUE)) throw new IOException(s.getString("label") + " must be between " + s.optInt("min") + " and " + s.optInt("max") + ".");
                    v = n;
                    break;
                case "switch": v = in.getBoolean(k); break;
                case "text":
                    v = in.getString(k).trim();
                    if (((String) v).isEmpty() && !s.optBoolean("optional")) throw new IOException(s.getString("label") + " cannot be empty.");
                    break;
                default: break;
            }
            if (!s.optBoolean("live") && !v.equals(now.get(k))) restart = true;
            now.put(k, v);
        }
        write(now);
        return restart;
    }
    private void write(JSONObject all) throws IOException {
        home.mkdirs();
        File f = new File(home, "config.json"), t = new File(home, "config.json.new");
        try (FileOutputStream o = new FileOutputStream(t)) { o.write(all.toString().getBytes(StandardCharsets.UTF_8)); o.getFD().sync(); }
        if (!t.renameTo(f)) throw new IOException("Cannot save the settings.");
        // Where old versions kept them, keys included
        if (prefs.contains("settings")) prefs.edit().remove("settings").apply();
    }
    int port() { return settings().optInt("port"); }
    boolean wanted() { return prefs.getBoolean("wanted", false); }
    void want(boolean b) { prefs.edit().putBoolean("wanted", b).commit(); }

    // life

    synchronized void start() {
        if (run) return;
        run = true;
        problem = "";
        state = "starting";
        keeper = new Thread(this::keep, "module-" + id);
        keeper.start();
    }
    /** Asks the program to finish, and ends it after five seconds if it has not. */
    void stop() {
        Thread t;
        synchronized (this) {
            run = false;
            t = keeper;
            keeper = null;
            if (process != null) process.destroy();
            if (t != null) t.interrupt();
        }
        if (t != null) try { t.join(8000); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
        state = "stopped";
        problem = "";
    }
    private void keep() {
        int failures = 0;
        while (run) {
            long began = SystemClock.elapsedRealtime();
            int code = -1;
            state = "starting";
            try {
                unpackWeb();
                synchronized (this) { write(settings()); }
                code = once();
            } catch (InterruptedException e) {
                if (!run) break;
            } catch (Exception e) {
                add("cannot start: " + e.getMessage());
                problem = "It could not be started: " + e.getMessage();
            }
            if (!run) break;
            String meaning = about.optJSONObject("exits") == null ? "" : about.optJSONObject("exits").optString(String.valueOf(code));
            // It has asked for this itself, for a setting that needs it
            if (meaning.equals("restart")) { failures = 0; continue; }
            if ("port-in-use".equals(meaning)) {
                problem = "Port " + port() + " is used by another app. Stop that app, or change the port here.";
                state = "failed";
                run = false;
                Hub.get(c).changed();
                return;
            }
            failures = SystemClock.elapsedRealtime() - began > 600_000 ? 0 : failures + 1;
            int wait = WAIT[Math.min(Math.max(failures, 1), WAIT.length) - 1];
            if (code >= 0) problem = "It stopped unexpectedly (code " + code + ").";
            add("stopped with code " + code + ", next try in " + wait + " s");
            state = "waiting";
            Hub.get(c).changed();
            try { Thread.sleep(wait * 1000L); } catch (InterruptedException e) { if (!run) break; }
        }
    }
    private int once() throws Exception {
        byte[] b = new byte[24];
        new SecureRandom().nextBytes(b);
        StringBuilder t = new StringBuilder();
        for (byte x : b) t.append(String.format("%02x", x));
        token = t.toString();
        runningPort = port();
        List<String> cmd = new ArrayList<>();
        cmd.add(new File(c.getApplicationInfo().nativeLibraryDir, about.getString("program")).getPath());
        JSONArray a = about.getJSONArray("arguments");
        File data = new File(home, "data");
        data.mkdirs();
        for (int i = 0; i < a.length(); i++) cmd.add(a.getString(i).replace("{data}", data.getPath()).replace("{config}", new File(home, "config.json").getPath()).replace("{web}", new File(home, "web").getPath()));
        ProcessBuilder p = new ProcessBuilder(cmd).directory(home);
        p.environment().put("MODULE_TOKEN", token);
        p.environment().put("MODULE_ROOTS", Hub.storage(c));
        String secret = Secret.get(c);
        if (secret != null) p.environment().put("MODULE_SECRET", secret);
        // The store does that
        if (!Updater.SUPPORTED) p.environment().put("UPDATE_CHECK", "off");
        p.environment().put("TMPDIR", c.getCacheDir().getPath());
        Process q;
        synchronized (this) {
            if (!run) throw new InterruptedException();
            q = process = p.start();
        }
        // Messages come on standard error and are only shown. What asks this app for something comes on standard output, which no message reaches.
        Thread lines = new Thread(() -> {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(q.getErrorStream()))) { for (String l; (l = r.readLine()) != null; ) add(l); } catch (IOException ignored) { }
        }, "log-" + id);
        Thread signals = new Thread(() -> {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(q.getInputStream()))) { for (String l; (l = r.readLine()) != null; ) if (l.equals("@settings")) Hub.get(c).settled(); else if (l.equals("@live")) { Live v = Hub.get(c).live; if (v != null) v.ring(this); } } catch (IOException ignored) { }
        }, "signals-" + id);
        lines.start();
        signals.start();
        try {
            for (int i = 0; i < 100 && q.isAlive(); i++) {
                if (healthy()) { state = "running"; problem = ""; since = System.currentTimeMillis(); Hub.get(c).changed(); break; }
                Thread.sleep(i < 20 ? 100 : 500);
            }
            int code = q.waitFor();
            lines.join(500);
            return code;
        } finally {
            // Standard input closes with it, which also ends the program
            q.destroy();
            if (!q.waitFor(5, TimeUnit.SECONDS)) q.destroyForcibly();
            synchronized (this) { process = null; }
        }
    }
    /**
     * Whether it is our own program that answers. "/_module/health" answers anyone, so while ours was still starting, another
     * server on the same port answered for it. The status is given only for the token of this start.
     */
    private boolean healthy() {
        try { return new JSONObject(ask("GET", "/_module/status", null)).has("version"); } catch (Exception e) { return false; }
    }
    private void unpackWeb() throws IOException {
        String zip = about.optString("web");
        if (zip.isEmpty()) return;
        File web = new File(home, "web"), mark = new File(home, "web.version");
        String want = Hub.version(c);
        if (mark.exists() && want.equals(new String(Hub.read(new FileInputStream(mark)), StandardCharsets.UTF_8))) return;
        File tmp = new File(home, "web.new");
        Hub.delete(tmp);
        String root = tmp.getCanonicalPath() + File.separator;
        try (ZipInputStream z = new ZipInputStream(new BufferedInputStream(c.getAssets().open("modules/" + id + "/" + zip)))) {
            byte[] b = new byte[65536];
            for (ZipEntry e; (e = z.getNextEntry()) != null; ) {
                File f = new File(tmp, e.getName());
                if (!f.getCanonicalPath().startsWith(root)) throw new IOException("bad file name in " + zip);
                if (e.isDirectory()) { f.mkdirs(); continue; }
                f.getParentFile().mkdirs();
                try (OutputStream o = new FileOutputStream(f)) { for (int n; (n = z.read(b)) > 0; ) o.write(b, 0, n); }
            }
        }
        Hub.delete(web);
        if (!tmp.renameTo(web)) throw new IOException("Cannot unpack the web app.");
        try (OutputStream o = new FileOutputStream(mark)) { o.write(want.getBytes(StandardCharsets.UTF_8)); }
    }

    /** A text from the packed web app, or null */
    String fromWeb(String name) throws IOException {
        try (ZipInputStream z = new ZipInputStream(new BufferedInputStream(c.getAssets().open("modules/" + id + "/" + about.getString("web"))))) {
            for (ZipEntry e; (e = z.getNextEntry()) != null; ) {
                if (e.getName().equals(name + ".gz")) return new String(Hub.read(new java.util.zip.GZIPInputStream(z)), StandardCharsets.UTF_8);
                if (e.getName().equals(name)) return new String(Hub.read(z), StandardCharsets.UTF_8);
            }
        } catch (JSONException e) { throw new IOException(e); }
        return null;
    }

    // talking to it

    /** Asks the running program something at its control address. */
    String ask(String method, String path, String body) throws IOException {
        return send(method, path, body == null ? null : body.getBytes(StandardCharsets.UTF_8), "application/json");
    }
    /** Hands the running program bytes as they are, at its control address. Fails when it refuses them. */
    void give(String path, byte[] body) throws IOException { send("POST", path, body, "application/octet-stream"); }
    private String send(String method, String path, byte[] body, String type) throws IOException {
        HttpURLConnection h = (HttpURLConnection) new URL("http://127.0.0.1:" + runningPort + path).openConnection();
        try {
            h.setConnectTimeout(2000);
            h.setReadTimeout(20000);
            h.setRequestMethod(method);
            h.setRequestProperty("Authorization", "Bearer " + token);
            if (body != null) {
                h.setDoOutput(true);
                h.setRequestProperty("Content-Type", type);
                // Sent as it is written, without another copy of a large body in memory
                h.setFixedLengthStreamingMode(body.length);
                try (OutputStream o = h.getOutputStream()) { o.write(body); }
            }
            int s = h.getResponseCode();
            InputStream in = s < 400 ? h.getInputStream() : h.getErrorStream();
            String t = in == null ? "" : new String(Hub.read(in), StandardCharsets.UTF_8);
            if (s >= 400) {
                String m = "";
                try { m = new JSONObject(t).optString("error"); } catch (JSONException ignored) { }
                throw new IOException(m.isEmpty() ? "The server answered " + s + "." : m);
            }
            return t.isEmpty() ? "null" : t;
        } finally { h.disconnect(); }
    }
    void add(String l) {
        synchronized (log) { log.add(l); while (log.size() > 300) log.poll(); }
    }
    String log() { synchronized (log) { return String.join("\n", log); } }
    /** Where it listens now, whatever the settings say about the next start */
    int livePort() { return running() ? runningPort : port(); }
    boolean running() { return state.equals("running"); }
    String describeProblem() { return problem.isEmpty() ? "Starting" : problem; }
    JSONObject describe() throws JSONException {
        return new JSONObject().put("about", about).put("settings", settings()).put("state", state).put("problem", problem).put("since", since).put("port", running() ? runningPort : port()).put("wanted", wanted());
    }
}
