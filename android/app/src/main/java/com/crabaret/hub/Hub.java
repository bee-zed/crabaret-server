package com.crabaret.hub;

import android.content.Context;
import android.content.SharedPreferences;
import java.io.*;
import java.net.*;
import java.util.*;

/** What the screens and the service share: the modules and the app's own settings. */
final class Hub {
    private static Hub one;
    final List<Module> modules = new ArrayList<>();
    final SharedPreferences prefs;
    volatile Runnable onChange, onSettings;
    /** Why modules are held back although the owner wants them running, or empty */
    volatile String held = "";
    /** Held back because the phone is too hot, so the screens can lead to the limit */
    volatile boolean heldForHeat;
    /** The heat limits that can be chosen, in °C. 0 is off. */
    static final List<Integer> HEAT_LIMITS = Arrays.asList(0, 40, 45, 50, 55, 60);
    /** What is being converted: {name, percent, why not}, or null */
    volatile Object[] converting;
    volatile Preparer preparer;
    volatile Live live;
    /** Somebody is watching a film that is converted meanwhile */
    volatile boolean watched;
    /** Battery level and heat over the last day: {time, level, tenths of a degree, charging} */
    private final ArrayDeque<long[]> power = new ArrayDeque<>();
    synchronized void note(int level, int heat, boolean charging) {
        power.add(new long[] {System.currentTimeMillis(), level, heat, charging ? 1 : 0});
        while (power.size() > 300 || power.peek()[0] < System.currentTimeMillis() - 86_400_000L) power.poll();
    }
    synchronized org.json.JSONArray history() throws org.json.JSONException {
        org.json.JSONArray a = new org.json.JSONArray();
        for (long[] p : power) a.put(new org.json.JSONObject().put("at", p[0]).put("level", p[1]).put("celsius", p[2] / 10.0).put("charging", p[3] == 1));
        return a;
    }

    static synchronized Hub get(Context c) {
        if (one == null) one = new Hub(c.getApplicationContext());
        return one;
    }
    private Hub(Context c) {
        prefs = c.getSharedPreferences("hub", 0);
        // The pause for heat used to be part of "Protect the battery": who had switched that off keeps no limit
        if (!prefs.contains("heatLimit")) prefs.edit().putInt("heatLimit", setting("protect") ? 45 : 0).apply();
        try {
            for (String id : c.getAssets().list("modules")) modules.add(new Module(c, id));
        } catch (Exception e) { throw new IllegalStateException(e); }
    }
    boolean setting(String k) { return prefs.getBoolean(k, !k.equals("onlyCharging")); }
    /** In °C, or 0 for no limit */
    int heatLimit() { return prefs.getInt("heatLimit", 45); }
    /** dark, light or system */
    String theme() { return prefs.getString("theme", "dark"); }
    Module module(String id) {
        for (Module m : modules) if (m.id.equals(id)) return m;
        throw new IllegalArgumentException("no module " + id);
    }
    boolean anyWanted() { for (Module m : modules) if (m.wanted()) return true; return false; }
    /** A module has changed its settings itself */
    void settled() { Runnable r = onSettings; if (r != null) r.run(); }
    void changed() { Runnable r = onChange; if (r != null) r.run(); ring(); Live v = live; if (v != null) v.ring(null); }
    void ring() { Preparer p = preparer; if (p != null) p.ring(); }

    static String version(Context c) {
        try { android.content.pm.PackageInfo p = c.getPackageManager().getPackageInfo(c.getPackageName(), 0); return p.versionName + "-" + p.lastUpdateTime; } catch (android.content.pm.PackageManager.NameNotFoundException e) { return ""; }
    }
    static byte[] read(InputStream in) throws IOException {
        try (InputStream i = in) { ByteArrayOutputStream o = new ByteArrayOutputStream(); byte[] b = new byte[8192]; for (int n; (n = i.read(b)) > 0; ) o.write(b, 0, n); return o.toByteArray(); }
    }
    /** The phone's storage places, one per line: the only ones in which a module may offer folders */
    static String storage(Context c) {
        StringBuilder o = new StringBuilder();
        for (android.os.storage.StorageVolume v : c.getSystemService(android.os.storage.StorageManager.class).getStorageVolumes()) {
            File d = null;
            if (android.os.Build.VERSION.SDK_INT >= 30) d = v.getDirectory(); else if (v.isPrimary()) d = android.os.Environment.getExternalStorageDirectory(); else if (v.getUuid() != null) d = new File("/storage/" + v.getUuid());
            if (d != null) o.append(d.getPath()).append('\n');
        }
        // An empty list would mean every place
        return o.length() == 0 ? "/storage/emulated/0\n" : o.toString();
    }
    static void delete(File f) {
        File[] l = f.listFiles();
        if (l != null) for (File x : l) delete(x);
        f.delete();
    }
    /** The address other devices on the home network can use, or empty */
    static String address() {
        String other = "";
        try {
            for (NetworkInterface n : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!n.isUp() || n.isLoopback()) continue;
                for (InetAddress a : Collections.list(n.getInetAddresses())) {
                    if (!(a instanceof Inet4Address) || !a.isSiteLocalAddress()) continue;
                    String name = n.getName();
                    if (name.startsWith("wlan") || name.startsWith("eth") || name.startsWith("ap") || name.startsWith("swlan")) return a.getHostAddress();
                    if (!name.startsWith("rmnet") && !name.startsWith("ccmni")) other = a.getHostAddress();
                }
            }
        } catch (SocketException ignored) { }
        return other;
    }
}
