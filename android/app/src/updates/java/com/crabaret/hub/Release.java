package com.crabaret.hub;

import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.function.IntPredicate;
import org.json.*;

/**
 * Reads the project's update file on GitHub and downloads what it names. It sends nothing about this phone.
 * Nothing here is Android's own, so that it can be tested on a computer: see scripts/check-installer.sh.
 */
final class Release {
    private static final String OURS = "https://github.com/bee-zed/crabaret/releases/", FILE = OURS + "latest/download/latest.json";
    private static final int MOST_BYTES = 100_000;
    /** What people get told */
    static final class Problem extends IOException { Problem(String s) { super(s); } }

    private final String address, ours;
    private final boolean test;
    Release() { this(FILE, OURS, false); }
    /** For tests on a computer. There, addresses of that computer may be asked too. */
    Release(String address, String ours, boolean test) { this.address = address; this.ours = ours; this.test = test; }

    /** One version: its number, the page about it, and the file for one kind of phone */
    static final class Found {
        final String version, notes, url, sha256;
        final long size, code;
        Found(String version, String notes, String url, String sha256, long size, long code) { this.version = version; this.notes = notes; this.url = url; this.sha256 = sha256; this.size = size; this.code = code; }
    }
    /** "1.10.0" as numbers, or null */
    static int[] numbers(String v) {
        if (!v.matches("[0-9]{1,6}(\\.[0-9]{1,6}){2}")) return null;
        String[] p = v.split("\\.");
        return new int[] {Integer.parseInt(p[0]), Integer.parseInt(p[1]), Integer.parseInt(p[2])};
    }
    static boolean newer(String there, String here) {
        int[] a = numbers(there), b = numbers(here);
        if (a == null || b == null) return false;
        for (int i = 0; i < 3; i++) if (a[i] != b[i]) return a[i] > b[i];
        return false;
    }
    /** An address of this project's releases, and nothing that would be read differently elsewhere */
    boolean ours(String url) {
        return url.startsWith(ours) && url.length() < 300 && !url.contains("..") && url.substring(ours.length()).matches("[A-Za-z0-9._+/-]+");
    }
    /** GitHub sends downloads on to its own download hosts, and nowhere else */
    private boolean mayAsk(URL u) {
        String h = u.getHost();
        if (test && u.getProtocol().equals("http") && h.equals("127.0.0.1")) return true;
        return u.getProtocol().equals("https") && u.getUserInfo() == null && (u.getPort() == -1 || u.getPort() == 443) && (h.equals("github.com") || h.endsWith(".githubusercontent.com"));
    }
    private HttpURLConnection open(String url) throws IOException {
        URL u = new URL(url);
        for (int i = 0; i < 5; i++) {
            if (!mayAsk(u)) throw new Problem("The update information is not valid, so it was ignored.");
            HttpURLConnection h;
            int s;
            try {
                h = (HttpURLConnection) u.openConnection();
                h.setInstanceFollowRedirects(false);
                h.setConnectTimeout(15_000);
                h.setReadTimeout(30_000);
                // Otherwise it would name the phone's model
                h.setRequestProperty("User-Agent", "media-server");
                h.setRequestProperty("Accept-Encoding", "identity");
                s = h.getResponseCode();
            } catch (IOException e) { throw new Problem("GitHub could not be reached. Check the phone's internet connection."); }
            if (s == 200) return h;
            String to = h.getHeaderField("Location");
            h.disconnect();
            if (s == 404) throw new Problem("No update information was found.");
            if (s < 300 || s >= 400 || to == null) throw new Problem("GitHub did not give the update information. Try again later.");
            u = new URL(u, to);
        }
        throw new Problem("The update information is not valid, so it was ignored.");
    }
    /** `kind`: the name of the file for this phone, or null when there is none */
    Found look(String kind) throws IOException {
        HttpURLConnection h = open(address);
        ByteArrayOutputStream o = new ByteArrayOutputStream();
        try (InputStream in = h.getInputStream()) {
            byte[] b = new byte[8192];
            for (int n; (n = in.read(b)) > 0; ) { o.write(b, 0, n); if (o.size() > MOST_BYTES) throw new Problem("The update information is not valid, so it was ignored."); }
            if (o.size() < h.getContentLengthLong()) throw new IOException("cut off");
        } catch (Problem e) { throw e; } catch (IOException e) { throw new Problem("GitHub could not be reached. Check the phone's internet connection."); } finally { h.disconnect(); }
        try {
            JSONObject v = new JSONObject(new String(o.toByteArray(), StandardCharsets.UTF_8));
            String version = v.getString("version"), notes = v.getString("notes");
            JSONObject all = v.getJSONObject("files"), f = kind == null ? null : all.optJSONObject(kind);
            if (numbers(version) == null || !ours(notes)) throw new JSONException("version");
            if (f == null) return new Found(version, notes, null, null, 0, 0);
            Found r = new Found(version, notes, f.getString("url"), f.getString("sha256").toLowerCase(java.util.Locale.ROOT), f.getLong("size"), f.getLong("versionCode"));
            if (!ours(r.url) || !r.sha256.matches("[0-9a-f]{64}") || r.size <= 0 || r.size > 500_000_000) throw new JSONException("file");
            return r;
        } catch (JSONException e) { throw new Problem("The update information is not valid, so it was ignored."); }
    }
    /** Writes the file, and keeps it only if it is the promised one. `goOn` gets the percent and says whether to continue; without it false comes back. */
    boolean download(Found f, File to, IntPredicate goOn) throws IOException {
        boolean good = false;
        HttpURLConnection h = null;
        try {
            h = open(f.url);
            MessageDigest d = MessageDigest.getInstance("SHA-256");
            long got = 0;
            try (InputStream in = h.getInputStream(); FileOutputStream o = new FileOutputStream(to)) {
                byte[] b = new byte[65536];
                for (int n; ; ) {
                    if (!goOn.test((int) (got * 100 / f.size))) return false;
                    try { n = in.read(b); } catch (IOException e) { throw new Problem("The download stopped. Check the phone's internet connection."); }
                    if (n < 0) break;
                    got += n;
                    if (got > f.size) break;
                    d.update(b, 0, n);
                    o.write(b, 0, n);
                }
                o.getFD().sync();
            }
            StringBuilder x = new StringBuilder();
            for (byte b : d.digest()) x.append(String.format("%02x", b));
            if (got < f.size) throw new Problem("The download stopped. Check the phone's internet connection.");
            if (got != f.size || !x.toString().equals(f.sha256)) throw new Problem("The downloaded file is not the right one, so it was deleted.");
            good = true;
            return true;
        } catch (java.security.NoSuchAlgorithmException e) { throw new IllegalStateException(e); } finally {
            if (h != null) h.disconnect();
            if (!good) to.delete();
        }
    }
}
