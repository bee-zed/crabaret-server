package com.crabaret.hub;

import android.content.*;
import android.net.Uri;
import org.json.JSONObject;

/** In a build for a store: the store updates the app, so this does nothing. The real one is in src/updates. */
final class Updater {
    static final boolean SUPPORTED = false;
    private static final Updater ONE = new Updater();
    static Updater get(Context c) { return ONE; }
    JSONObject describe() { return null; }
    void check() { throw new IllegalStateException("Updates of this app come from the store."); }
    void load() { check(); }
    void install() { check(); }
    void cancel() { }
    Intent permission() { check(); return null; }
    Uri notes(String url) { check(); return null; }
}
