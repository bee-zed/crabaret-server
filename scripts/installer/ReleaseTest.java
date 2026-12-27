package com.crabaret.hub;

import java.io.*;
import java.nio.file.*;

/** Runs the phone app's downloader against scripts/fake-updates.mjs. Started by scripts/check-installer.sh. */
class ReleaseTest {
    static int bad = 0;
    static void is(String what, Object got, Object want) { boolean ok = want.equals(got); if (!ok) bad++; System.out.println((ok ? "ok   " : "FAIL ") + what + (ok ? "" : ": " + got)); }
    interface Act { Object go() throws Exception; }
    static String said(Act a) { try { return "no problem: " + a.go(); } catch (Release.Problem e) { return e.getMessage(); } catch (Exception e) { return "not in words: " + e; } }
    public static void main(String[] a) throws Exception {
        String at = "http://127.0.0.1:" + a[0] + "/", ours = at + "ours/", arm = "server-android-arm64";
        File to = new File(a[1], "update.apk");
        String invalid = "The update information is not valid, so it was ignored.", offline = "GitHub could not be reached. Check the phone's internet connection.", wrong = "The downloaded file is not the right one, so it was deleted.", cut = "The download stopped. Check the phone's internet connection.";
        is("newer", Release.newer("0.10.0", "0.9.9"), true);
        for (String v : new String[] {"0.3.0", "0.2.9", "", "9", "9.0.0-beta", "+9.0.0", "9.0.0.0", "99999999999.0.0"}) is("not newer: " + v, Release.newer(v, "0.3.0"), false);
        Release real = new Release();
        is("our address", real.ours("https://github.com/bee-zed/crabaret/releases/download/v0.4.0/a.apk"), true);
        for (String u : new String[] {"http://github.com/bee-zed/crabaret/releases/a", "https://github.com/other/crabaret/releases/a", "https://github.com/bee-zed/crabaret/releases/../../../evil/a", "https://github.com/bee-zed/crabaret/releases/%2e%2e/a", "https://github.com/bee-zed/crabaret/releases/", "https://github.com/bee-zed/crabaret/releases/a?b", "https://github.com/bee-zed/crabaret/releases/a#b", "https://github.com.evil.org/bee-zed/crabaret/releases/a"}) is("not ours: " + u, real.ours(u), false);
        java.util.function.Function<String, Release> r = p -> new Release(at + p, ours, true);
        Release.Found f = r.apply("file/good").look(arm);
        is("version", f.version + " " + f.code, "9.1.0 99");
        is("another kind of phone", String.valueOf(r.apply("file/good").look("server-android-mips").url), "null");
        is("sent on by GitHub", r.apply("file/sent-on").look(arm).version, "9.1.0");
        for (String[] x : new String[][] {{"file/sent-away", invalid}, {"file/in-circles", invalid}, {"file/other-host", invalid}, {"file/garbage", invalid}, {"file/too-large", invalid}, {"file/bad-hash-text", invalid}, {"file/no-code", invalid}, {"file/cut", offline}, {"file/none", "No update information was found."}, {"file/busy", "GitHub did not give the update information. Try again later."}}) is(x[0], said(() -> r.apply(x[0]).look(arm)), x[1]);
        is("no network", said(() -> new Release("http://127.0.0.1:9/", ours, true).look(arm)), offline);
        is("the real one asks only GitHub", said(() -> new Release(at + "file/good", ours, false).look(arm)), invalid);
        int[] last = {-1};
        is("download", r.apply("").download(f, to, p -> { last[0] = p; return true; }), true);
        is("all of it", Files.size(to.toPath()) + " " + last[0], f.size + " 100");
        is("cancelled", r.apply("").download(f, to, p -> p < 40), false);
        is("nothing stays", to.exists(), false);
        for (String[] x : new String[][] {{"changed", wrong}, {"longer", wrong}, {"shorter", cut}, {"broken", cut}, {"missing", "No update information was found."}, {"elsewhere", invalid}}) {
            Release.Found g = new Release.Found(f.version, f.notes, ours + x[0], f.sha256, f.size, f.code);
            is("download " + x[0], said(() -> r.apply("").download(g, to, p -> true)), x[1]);
            is("nothing stays", to.exists(), false);
        }
        System.out.println(bad == 0 ? "all passed" : bad + " FAILED");
        System.exit(bad == 0 ? 0 : 1);
    }
}
