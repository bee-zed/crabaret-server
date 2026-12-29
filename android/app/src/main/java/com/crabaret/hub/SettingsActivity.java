package com.crabaret.hub;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.net.Uri;
import android.os.*;
import android.view.WindowInsets;
import android.webkit.*;
import org.json.*;

/**
 * The web app's own Settings, so that there is one set of settings and not two. It has no bridge to the phone:
 * pages from a server never get more than a browser would give them. It closes when the visitor leaves Settings.
 */
public class SettingsActivity extends Activity {
    static final String MODULE = "module", PATH = "path";
    /** The web app's addresses that belong to Settings. Everything else is for a browser. */
    private static final String INSIDE = "/(dashboard|mypreferences\\w*|userprofile|quickconnect|configurationpage)([/?].*)?";
    private WebView view;
    private String origin;
    private boolean entered;
    /** Waits for the file that the visitor is choosing, for example a profile picture */
    private ValueCallback<Uri[]> choosing;
    private static final int CHOOSE = 1;

    @SuppressLint("SetJavaScriptEnabled")
    @Override protected void onCreate(Bundle b) {
        Hub hub = Hub.get(this);
        String theme = hub.theme();
        boolean light = theme.equals("light") || theme.equals("system") && (getResources().getConfiguration().uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK) != android.content.res.Configuration.UI_MODE_NIGHT_YES;
        if (light) setTheme(R.style.AppLight);
        super.onCreate(b);
        Module m;
        try { m = hub.module(getIntent().getStringExtra(MODULE)); } catch (IllegalArgumentException e) { finish(); return; }
        origin = "http://127.0.0.1:" + m.livePort();
        view = new WebView(this);
        view.setBackgroundColor(getColor(light ? R.color.ground_light : R.color.ground));
        WebSettings s = view.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setAllowContentAccess(false);
        s.setAllowFileAccess(false);
        view.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                if (r.getUrl().toString().startsWith(origin + "/")) return false;
                // The same server at its new port: these pages are no longer its pages
                if ("127.0.0.1".equals(r.getUrl().getHost())) finish(); else if ("https".equals(r.getUrl().getScheme())) browse(r.getUrl());
                return true;
            }
            @Override public void doUpdateVisitedHistory(WebView v, String url, boolean again) {
                String at = Uri.parse(url).getEncodedFragment();
                if (at == null || !url.startsWith(origin + "/web/")) return;
                if (at.matches(INSIDE)) { if (!entered) { entered = true; v.clearHistory(); } } else if (entered) finish();
            }
            @Override public void onReceivedError(WebView v, WebResourceRequest r, WebResourceError e) { if (r.isForMainFrame()) finish(); }
            @Override public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) { finish(); return true; }
        });
        // Links that ask for a new window, such as the one to The Movie Database
        s.setSupportMultipleWindows(true);
        view.setWebChromeClient(new WebChromeClient() {
            @Override public boolean onCreateWindow(WebView v, boolean dialog, boolean tapped, Message reply) {
                WebView.HitTestResult hit = v.getHitTestResult();
                if (tapped && hit.getExtra() != null && hit.getExtra().startsWith("https://")) browse(Uri.parse(hit.getExtra()));
                return false;
            }
            // A page asks for a file, as with "Add Image": the phone's own chooser, as in a browser
            @Override public boolean onShowFileChooser(WebView v, ValueCallback<Uri[]> answer, FileChooserParams asked) {
                if (choosing != null) choosing.onReceiveValue(null);
                choosing = answer;
                try { startActivityForResult(asked.createIntent(), CHOOSE); } catch (android.content.ActivityNotFoundException e) {
                    choosing = null; answer.onReceiveValue(null);
                    android.widget.Toast.makeText(SettingsActivity.this, "This phone has no app to choose a file with.", android.widget.Toast.LENGTH_LONG).show();
                }
                return true;
            }
        });
        view.setOnApplyWindowInsetsListener((v, in) -> {
            int keys = Build.VERSION.SDK_INT >= 30 ? in.getInsets(WindowInsets.Type.ime()).bottom : 0;
            v.setPadding(0, 0, 0, 0);
            android.view.DisplayCutout hole = Build.VERSION.SDK_INT >= 28 ? in.getDisplayCutout() : null;
            int left = Math.max(in.getSystemWindowInsetLeft(), hole == null ? 0 : hole.getSafeInsetLeft()), right = Math.max(in.getSystemWindowInsetRight(), hole == null ? 0 : hole.getSafeInsetRight());
            ((android.view.View) v.getParent()).setPadding(left, in.getSystemWindowInsetTop(), right, Math.max(keys, in.getSystemWindowInsetBottom()));
            return in.consumeSystemWindowInsets();
        });
        android.widget.FrameLayout frame = new android.widget.FrameLayout(this);
        frame.addView(view);
        frame.setSystemUiVisibility(frame.getSystemUiVisibility() | android.view.View.SYSTEM_UI_FLAG_LAYOUT_STABLE | android.view.View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | android.view.View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        setContentView(frame);
        String path = getIntent().getStringExtra(PATH);
        new Thread(() -> enter(m, path == null || !path.matches(INSIDE) ? "/mypreferencesmenu" : path, light)).start();
    }
    private void enter(Module m, String path, boolean light) {
        try {
            JSONObject a = new JSONObject(m.ask("POST", "/_module/sign-in", "{}"));
            JSONObject server = new JSONObject().put("Id", a.getString("server")).put("Name", a.getString("name")).put("AccessToken", a.getString("token")).put("UserId", a.getString("user"))
                .put("ManualAddress", origin).put("LastConnectionMode", 2).put("DateLastAccessed", System.currentTimeMillis());
            String keep = "localStorage.setItem('jellyfin_credentials'," + text(new JSONObject().put("Servers", new JSONArray().put(server)).toString()) + ");localStorage.setItem('enableAutoLogin','true');"
                + "localStorage.setItem(" + text(a.getString("user") + "-appTheme") + ",'" + (light ? "light" : "dark") + "');";
            // The sign-in is put in place before the web app starts, and never appears in an address
            String page = "<!doctype html><meta charset=utf-8><script>" + keep + "location.replace('/web/#" + path + "')</script>";
            runOnUiThread(() -> { if (!isDestroyed()) view.loadDataWithBaseURL(origin + "/web/start", page, "text/html", "utf-8", null); });
        } catch (Exception e) {
            runOnUiThread(() -> { android.widget.Toast.makeText(this, e.getMessage() == null ? "Settings could not be opened." : e.getMessage(), android.widget.Toast.LENGTH_LONG).show(); finish(); });
        }
    }
    /** As text in a script inside a page: a name with a tag in it stays text */
    private static String text(String s) { return JSONObject.quote(s).replace("<", "\\u003c").replace("\u2028", "\\u2028").replace("\u2029", "\\u2029"); }
    private void browse(Uri u) { try { startActivity(new android.content.Intent(android.content.Intent.ACTION_VIEW, u)); } catch (android.content.ActivityNotFoundException e) { /* no browser */ } }
    /** The chooser closed: the page gets the chosen file, or nothing */
    @Override protected void onActivityResult(int request, int result, android.content.Intent data) {
        if (request != CHOOSE || choosing == null) return;
        choosing.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(result, data)); choosing = null;
    }
    @Override public void onBackPressed() { if (view != null && view.canGoBack()) view.goBack(); else finish(); }
    @Override protected void onDestroy() { if (choosing != null) { choosing.onReceiveValue(null); choosing = null; } if (view != null) { ((android.view.ViewGroup) view.getParent()).removeView(view); view.destroy(); } super.onDestroy(); }
}
