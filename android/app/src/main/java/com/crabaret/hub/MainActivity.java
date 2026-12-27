package com.crabaret.hub;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.*;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.*;
import android.provider.Settings;
import android.webkit.*;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.*;

/** The screens are one page inside the app (assets/ui). This class answers what that page asks for. */
public class MainActivity extends Activity {
    private static final String PAGE = "file:///android_asset/ui/index.html";
    private final ExecutorService work = Executors.newFixedThreadPool(3);
    private WebView view;
    private Hub hub;

    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
    @Override protected void onCreate(Bundle b) {
        hub = Hub.get(this);
        String theme = hub.theme();
        boolean light = theme.equals("light") || theme.equals("system") && (getResources().getConfiguration().uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK) != android.content.res.Configuration.UI_MODE_NIGHT_YES;
        if (light) setTheme(R.style.AppLight);
        super.onCreate(b);
        view = new WebView(this);
        view.setBackgroundColor(getColor(light ? R.color.ground_light : R.color.ground));
        WebSettings s = view.getSettings();
        s.setJavaScriptEnabled(true);
        s.setAllowContentAccess(false);
        s.setTextZoom((int) (getResources().getConfiguration().fontScale * 100));
        // Only the page that ships with the app ever loads here, so nothing else can reach the bridge
        view.setWebViewClient(new WebViewClient() {
            // The space for the status and navigation bars is known before the page is, so it is given again
            @Override public void onPageFinished(WebView v, String u) { v.requestApplyInsets(); }
            // Android ends the page to free memory. Without this answer it would end the app too, and the servers with it.
            @Override public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) { recreate(); return true; }
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) { return !r.getUrl().toString().equals(PAGE); }
            @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
                return r.getUrl().toString().startsWith("file:///android_asset/ui/") ? null : new WebResourceResponse("text/plain", "utf-8", null);
            }
        });
        view.addJavascriptInterface(new Bridge(), "Hub");
        view.setOnApplyWindowInsetsListener((v, in) -> {
            float d = getResources().getDisplayMetrics().density;
            int keys = Build.VERSION.SDK_INT >= 30 ? in.getInsets(android.view.WindowInsets.Type.ime()).bottom : 0;
            android.view.DisplayCutout hole = Build.VERSION.SDK_INT >= 28 ? in.getDisplayCutout() : null;
            float left = Math.max(in.getSystemWindowInsetLeft(), hole == null ? 0 : hole.getSafeInsetLeft()), right = Math.max(in.getSystemWindowInsetRight(), hole == null ? 0 : hole.getSafeInsetRight());
            js("(s=>{s.setProperty('--top','" + in.getSystemWindowInsetTop() / d + "px');s.setProperty('--bottom','" + Math.max(keys, in.getSystemWindowInsetBottom()) / d + "px');s.setProperty('--left','" + left / d + "px');s.setProperty('--right','" + right / d + "px')})(document.documentElement.style);window.app&&app.edges()");
            return in;
        });
        view.setSystemUiVisibility(view.getSystemUiVisibility() | android.view.View.SYSTEM_UI_FLAG_LAYOUT_STABLE | android.view.View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | android.view.View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        setContentView(view);
        view.loadUrl(PAGE + (light ? "#light" : "#dark"));
    }
    /** Android, or "Force stop", may have ended the servers. What the owner left on goes on again when the app is opened. */
    @Override protected void onResume() { super.onResume(); if (hub.anyWanted()) HubService.wake(this); view.onResume(); view.requestApplyInsets(); js("window.app&&app.shown(true)"); }
    @Override protected void onPause() { js("window.app&&app.shown(false)"); view.onPause(); super.onPause(); }
    @Override protected void onDestroy() { work.shutdown(); view.destroy(); super.onDestroy(); }
    @Override public void onBackPressed() { view.evaluateJavascript("!!(window.app&&app.back())", r -> { if (!"true".equals(r)) moveTaskToBack(true); }); }
    private void js(String s) { view.evaluateJavascript(s, null); }

    private final class Bridge {
        /** The page asks; the answer goes back to app.answer(id, ok, value). */
        @JavascriptInterface public void call(int id, String what, String args) {
            work.execute(() -> {
                boolean ok = true;
                Object out;
                try { out = answer(what, new JSONObject(args)); } catch (Exception e) { ok = false; out = e.getMessage() == null ? e.toString() : e.getMessage(); }
                String text = out == null ? "null" : out instanceof String ? JSONObject.quote((String) out) : out.toString();
                String line = "app.answer(" + id + "," + ok + "," + text.replace("\u2028", "\\u2028").replace("\u2029", "\\u2029") + ")";
                runOnUiThread(() -> { if (!isDestroyed()) js(line); });
            });
        }
    }
    private Object answer(String what, JSONObject a) throws Exception {
        switch (what) {
            case "state": return state();
            case "start": hub.module(a.getString("module")).want(true); wake(); return null;
            case "stop": hub.module(a.getString("module")).want(false); wake(); return null;
            case "restart": { Module m = hub.module(a.getString("module")); m.stop(); m.want(true); wake(); return null; }
            case "save": return hub.module(a.getString("module")).save(a.getJSONObject("settings"));
            case "set": hub.prefs.edit().putBoolean(a.getString("key"), a.getBoolean("on")).commit(); if (hub.anyWanted()) wake(); return null;
            case "heatLimit": {
                int celsius = a.getInt("celsius");
                if (!Hub.HEAT_LIMITS.contains(celsius)) throw new IllegalArgumentException("No such heat limit: " + celsius);
                hub.prefs.edit().putInt("heatLimit", celsius).commit();
                if (hub.anyWanted()) wake();
                return null;
            }
            case "theme": hub.prefs.edit().putString("theme", a.getString("theme")).commit(); runOnUiThread(this::recreate); return null;
            case "ask": {
                String path = a.getString("path");
                if (!path.startsWith("/_module/")) throw new IllegalArgumentException("not a control address");
                Object said = new JSONTokener(hub.module(a.getString("module")).ask(a.getString("method"), path, a.has("body") ? a.getJSONObject("body").toString() : null)).nextValue();
                // Only now does the module know about the change, so only now can it have new work
                if (!a.getString("method").equals("GET")) hub.ring();
                return said;
            }
            case "settings": { String id = a.getString("module"), path = a.optString("path"); runOnUiThread(() -> startActivity(new Intent(this, SettingsActivity.class).putExtra(SettingsActivity.MODULE, id).putExtra(SettingsActivity.PATH, path))); return null; }
            case "updateCheck": Updater.get(this).check(); return null;
            case "updateLoad": Updater.get(this).load(); return null;
            case "updateCancel": Updater.get(this).cancel(); return null;
            case "updateInstall": Updater.get(this).install(); return null;
            case "updateNotes": open(new Intent(Intent.ACTION_VIEW, Updater.get(this).notes(a.getString("url")))); return null;
            case "source": open(new Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/bee-zed/crabaret"))); return null;
            case "licence": {
                String name = a.getString("name");
                if (name.equals("web")) { StringBuilder all = new StringBuilder(); for (Module m : hub.modules) { String t = m.fromWeb("licences.txt"); if (t != null) all.append(t); } return all.toString(); }
                if (!name.matches("[a-z0-9-]+")) throw new IllegalArgumentException("no such licence");
                return new String(Hub.read(getAssets().open("licences/" + name + ".txt")), java.nio.charset.StandardCharsets.UTF_8);
            }
            case "history": return hub.history();
            case "log": return hub.module(a.getString("module")).log();
            case "allow": runOnUiThread(() -> allow(a.optString("what"))); return null;
            case "open": { Module m = hub.module(a.getString("module")); open(new Intent(Intent.ACTION_VIEW, Uri.parse("http://127.0.0.1:" + m.port() + m.about.optString("open", "/")))); return null; }
            case "share": open(Intent.createChooser(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, a.getString("text")), null)); return null;
            case "copy": getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("", a.getString("text"))); return null;
            default: throw new IllegalArgumentException("unknown request " + what);
        }
    }
    private void wake() { HubService.wake(this); }
    private void open(Intent i) { try { startActivity(i); } catch (ActivityNotFoundException e) { throw new IllegalStateException("No app on this phone can open it."); } }

    private JSONObject state() throws JSONException {
        JSONArray l = new JSONArray();
        for (Module m : hub.modules) l.put(m.describe());
        Intent p = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        JSONObject device = new JSONObject().put("name", Build.MODEL).put("address", Hub.address());
        if (p != null) device.put("battery", p.getIntExtra(BatteryManager.EXTRA_LEVEL, 0) * 100 / Math.max(1, p.getIntExtra(BatteryManager.EXTRA_SCALE, 100))).put("charging", p.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0).put("celsius", p.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) / 10.0);
        StatFs f = new StatFs(getFilesDir().getPath());
        device.put("freeBytes", f.getAvailableBytes());
        JSONObject set = new JSONObject();
        for (String k : new String[] {"startAtBoot", "onlyCharging", "keepAwake", "protect"}) set.put(k, hub.setting(k));
        set.put("heatLimit", hub.heatLimit());
        JSONObject may = new JSONObject().put("files", files()).put("battery", getSystemService(PowerManager.class).isIgnoringBatteryOptimizations(getPackageName())).put("notifications", Build.VERSION.SDK_INT < 33 || checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED);
        // Huawei closes apps on its own, whatever Android's battery setting says. Apps cannot read whether it was allowed, only that the page was opened.
        if (huawei()) may.put("launch", hub.prefs.getBoolean("launchSeen", false));
        Object[] now = hub.converting;
        return new JSONObject().put("modules", l).put("device", device).put("settings", set).put("may", may).put("theme", hub.theme()).put("held", hub.held).put("heldForHeat", hub.heldForHeat).put("updates", Updater.get(this).describe()).put("converting", now == null ? JSONObject.NULL : new JSONObject().put("name", now[0]).put("percent", now[1]).put("why", now[2])).put("version", getString(R.string.app_name) + " " + Hub.version(this).split("-")[0]);
    }
    private static boolean huawei() { return Build.MANUFACTURER.equalsIgnoreCase("huawei") || Build.MANUFACTURER.equalsIgnoreCase("honor"); }
    /** The page has another name in each version of Huawei's Android, and some versions do not let other apps open it */
    private void launchPage() {
        String[] pages = {"startupmgr.ui.StartupNormalAppListActivity", "appcontrol.activity.StartupAppControlActivity", "optimize.process.ProtectActivity", "optimize.bootstart.BootStartActivity"};
        hub.prefs.edit().putBoolean("launchSeen", true).apply();
        for (String page : pages) {
            try { startActivity(new Intent().setClassName("com.huawei.systemmanager", "com.huawei.systemmanager." + page)); return; } catch (ActivityNotFoundException | SecurityException e) { /* the next one */ }
        }
        startActivity(new Intent(Settings.ACTION_SETTINGS));
    }
    private boolean files() { return Build.VERSION.SDK_INT >= 30 ? Environment.isExternalStorageManager() : checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED; }

    @SuppressLint("BatteryLife")
    private void allow(String what) {
        Uri me = Uri.parse("package:" + getPackageName());
        try {
            switch (what) {
                case "files":
                    if (Build.VERSION.SDK_INT >= 30) startActivity(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, me)); else requestPermissions(new String[] {Manifest.permission.READ_EXTERNAL_STORAGE}, 1);
                    break;
                case "battery": startActivity(new Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, me)); break;
                case "launch": launchPage(); break;
                case "install": startActivity(Updater.get(this).permission()); break;
                case "notifications": if (Build.VERSION.SDK_INT >= 33) requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 2); break;
                default: break;
            }
        } catch (ActivityNotFoundException e) { startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, me)); }
    }
}
