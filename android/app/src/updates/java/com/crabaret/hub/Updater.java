package com.crabaret.hub;

import android.app.PendingIntent;
import android.content.*;
import android.content.pm.*;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import java.io.*;
import java.util.*;
import org.json.*;

/**
 * Updates of this app, for people who did not get it from a store. It looks and downloads only when somebody presses a button;
 * the once-a-day look is the server's. Android's own installer asks before anything is installed.
 * The Play Store does not allow this, so a build with -Pstore has the empty class in src/store instead.
 */
final class Updater {
    static final boolean SUPPORTED = true;
    private static Updater one;
    static synchronized Updater get(Context c) { if (one == null) one = new Updater(c.getApplicationContext()); return one; }

    private final Context c;
    private final SharedPreferences prefs;
    private final File file;
    private final Release release = new Release();
    /** idle, loading, ready (the file is here and is the right one), asking (Android's installer has it) */
    private volatile String state = "idle", problem = "";
    private volatile int percent, session = -1;
    private volatile boolean cancelled;

    private Updater(Context c) {
        this.c = c;
        prefs = c.getSharedPreferences("updates", 0);
        file = new File(c.getCacheDir(), "update.apk");
        // From before, perhaps the version that runs now
        file.delete();
    }
    private String here() { return Hub.version(c).split("-")[0]; }
    private static String kind() {
        String a = Build.SUPPORTED_ABIS.length == 0 ? "" : Build.SUPPORTED_ABIS[0];
        return a.equals("arm64-v8a") ? "server-android-arm64" : a.startsWith("armeabi") ? "server-android-arm32" : null;
    }
    JSONObject describe() throws JSONException {
        String v = prefs.getString("version", "");
        return new JSONObject().put("here", here()).put("newest", Release.newer(v, here()) ? v : "").put("notes", prefs.getString("notes", "")).put("size", prefs.getLong("size", 0)).put("at", prefs.getLong("at", 0))
            .put("state", state).put("percent", percent).put("problem", problem).put("mayInstall", c.getPackageManager().canRequestPackageInstalls());
    }
    private Release.Found look() throws IOException {
        Release.Found f = release.look(kind());
        prefs.edit().putString("version", f.version).putString("notes", f.notes).putLong("size", f.size).putLong("at", System.currentTimeMillis()).apply();
        return f;
    }
    void check() throws IOException { look(); }
    /** The page about the newest version */
    Uri notes(String url) {
        if (!release.ours(url)) throw new IllegalArgumentException("not a page of this project");
        return Uri.parse(url);
    }
    Intent permission() { return new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + c.getPackageName())); }
    void cancel() { cancelled = true; }
    /** Downloads and checks. The page then asks for install(). */
    synchronized void load() {
        if (state.equals("loading")) return;
        state = "loading"; problem = ""; percent = 0; cancelled = false;
        new Thread(() -> {
            String said = "", next = "idle";
            try {
                Release.Found f = look();
                if (f.url == null) throw new IOException("There is no app file for this phone's processor.");
                if (!Release.newer(f.version, here())) throw new IOException("This is the newest version.");
                // The file, and Android's copy of it
                if (c.getCacheDir().getUsableSpace() < f.size * 3) throw new IOException("There is not enough free space on this phone.");
                if (release.download(f, file, p -> { percent = p; return !cancelled; })) { fits(); next = "ready"; }
            } catch (Exception e) { said = e.getMessage() == null ? "The update could not be downloaded." : e.getMessage(); }
            if (!next.equals("ready")) file.delete();
            problem = said;
            state = next;
        }, "update").start();
    }
    /** The same app, newer, and signed with the same key. Android checks this too, but would only say that it failed. */
    private void fits() throws IOException {
        PackageManager m = c.getPackageManager();
        PackageInfo its = null;
        Set<Signature> a = null, b = null;
        for (int flag : Build.VERSION.SDK_INT >= 28 ? new int[] {PackageManager.GET_SIGNING_CERTIFICATES, PackageManager.GET_SIGNATURES} : new int[] {PackageManager.GET_SIGNATURES}) {
            its = m.getPackageArchiveInfo(file.getPath(), flag);
            if (its == null) break;
            try { a = signers(m.getPackageInfo(c.getPackageName(), flag)); } catch (PackageManager.NameNotFoundException e) { throw new IOException(e); }
            b = signers(its);
            // Some versions of Android do not tell the newer way for a file
            if (!a.isEmpty() && !b.isEmpty()) break;
        }
        if (its == null || !c.getPackageName().equals(its.packageName)) throw new IOException("The downloaded file is not this app, so it was deleted.");
        if (a.isEmpty() || !a.equals(b)) throw new IOException("The downloaded file is not signed by the makers of this app, so it was deleted.");
        try { if (code(its) <= code(m.getPackageInfo(c.getPackageName(), 0))) throw new IOException("The downloaded file is not newer than this app, so it was deleted."); } catch (PackageManager.NameNotFoundException e) { throw new IOException(e); }
    }
    @SuppressWarnings("deprecation") private static long code(PackageInfo p) { return Build.VERSION.SDK_INT >= 28 ? p.getLongVersionCode() : p.versionCode; }
    @SuppressWarnings("deprecation") private static Set<Signature> signers(PackageInfo p) {
        Signature[] s = Build.VERSION.SDK_INT >= 28 && p.signingInfo != null ? p.signingInfo.getApkContentsSigners() : p.signatures;
        return s == null ? new HashSet<>() : new HashSet<>(Arrays.asList(s));
    }
    /** Gives the checked file to Android's installer, which asks the owner */
    synchronized void install() throws IOException {
        // Also when Android's question was left without an answer
        if (!state.equals("ready") && !state.equals("asking")) return;
        fits();
        problem = "";
        session = -1;
        state = "asking";
        PackageInstaller i = c.getPackageManager().getPackageInstaller();
        int id = -1;
        try {
            for (PackageInstaller.SessionInfo old : i.getMySessions()) i.abandonSession(old.getSessionId());
            PackageInstaller.SessionParams p = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            p.setAppPackageName(c.getPackageName());
            p.setSize(file.length());
            if (Build.VERSION.SDK_INT >= 31) p.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED);
            id = session = i.createSession(p);
            try (PackageInstaller.Session s = i.openSession(id)) {
                try (InputStream in = new FileInputStream(file); OutputStream o = s.openWrite("app", 0, file.length())) { byte[] b = new byte[65536]; for (int n; (n = in.read(b)) > 0; ) o.write(b, 0, n); s.fsync(o); }
                // Android writes its answer into this intent, so it has to be a changeable one. It names our own class and nothing else can use it.
                Intent back = new Intent(c, UpdateReceiver.class).putExtra("id", id);
                s.commit(PendingIntent.getBroadcast(c, id, back, PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0)).getIntentSender());
            }
        } catch (IOException | RuntimeException e) {
            if (id >= 0) try { i.abandonSession(id); } catch (RuntimeException ignored) { }
            state = "ready";
            throw new IOException("Android's installer did not take the file. Try again.", e);
        }
    }
    void answered(Context at, Intent i) {
        // About an earlier try
        if (i.getIntExtra("id", -2) != session) return;
        int s = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (s == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            @SuppressWarnings("deprecation") Intent ask = i.getParcelableExtra(Intent.EXTRA_INTENT);
            try { if (ask != null) { at.startActivity(ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); return; } } catch (RuntimeException e) { /* told below */ }
            problem = "Android's installer could not be opened.";
        } else if (s == PackageInstaller.STATUS_SUCCESS) { state = "idle"; return; }
        else problem = s == PackageInstaller.STATUS_FAILURE_ABORTED ? "It was not installed." : s == PackageInstaller.STATUS_FAILURE_STORAGE ? "There is not enough free space on this phone." : s == PackageInstaller.STATUS_FAILURE_BLOCKED ? "This phone does not allow the installation." : "Android did not install it.";
        state = file.exists() ? "ready" : "idle";
    }
}
