package com.crabaret.hub;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;

/** One track of a film as a growing row of files. What is finished stays valid when the work is interrupted. */
final class Pieces {
    private final File dir, list;
    private final String name;
    private final int scale;
    private final double most;
    private final List<Long> lengths = new ArrayList<>();
    private final List<Fmp4.Sample> now = new ArrayList<>();
    private long bytes;
    /** Where the finished pieces end */
    long end;

    Pieces(File dir, String name, int scale, double most) throws IOException {
        this.dir = dir; this.name = name; this.scale = scale; this.most = most;
        list = new File(dir, name + ".done");
        if (!list.exists()) return;
        // Lines end with a full stop, so that a half written one is noticed
        StringBuilder good = new StringBuilder();
        for (String l : new String(Files.readAllBytes(list.toPath()), StandardCharsets.UTF_8).split("\n")) {
            File f = new File(dir, file(lengths.size()));
            if (!l.matches("\\d+\\.") || !f.exists()) break;
            lengths.add(Long.parseLong(l.substring(0, l.length() - 1)));
            end += lengths.get(lengths.size() - 1);
            bytes += f.length();
            good.append(l).append('\n');
        }
        put(list, good.toString().getBytes(StandardCharsets.UTF_8));
    }
    private String file(int n) { return String.format(Locale.ROOT, "%s-%05d.m4s", name, n); }
    static void put(File f, byte[] b) throws IOException {
        File t = new File(f.getPath() + ".new");
        try (FileOutputStream o = new FileOutputStream(t)) { o.write(b); o.getFD().sync(); }
        if (!t.renameTo(f)) throw new IOException("cannot save " + f.getName());
    }
    /** Keeps the start file. If the converter now works differently than for the pieces already there, those are given up. */
    boolean start(byte[] init) throws IOException {
        File f = new File(dir, name + "-start.mp4");
        if (f.exists() && Arrays.equals(Files.readAllBytes(f.toPath()), init)) return true;
        boolean fresh = lengths.isEmpty();
        lengths.clear(); end = 0; bytes = 0;
        Files.deleteIfExists(list.toPath());
        put(f, init);
        return fresh;
    }
    /** Times must grow. A piece ends before a key picture once it is long enough. */
    void add(Fmp4.Sample s) throws IOException {
        if (!now.isEmpty()) {
            Fmp4.Sample last = now.get(now.size() - 1);
            if (last.length == 0) last.length = s.at - last.at;
            if (last.length <= 0) throw new IOException("pictures come in the wrong order");
            if (s.key && s.at - now.get(0).at >= most * scale) flush();
        }
        now.add(s);
    }
    private void flush() throws IOException {
        if (now.isEmpty()) return;
        long n = 0;
        for (Fmp4.Sample s : now) n += s.length;
        byte[] b = Fmp4.piece(lengths.size() + 1, now);
        put(new File(dir, file(lengths.size())), b);
        try (FileOutputStream o = new FileOutputStream(list, true)) { o.write((n + ".\n").getBytes(StandardCharsets.UTF_8)); o.getFD().sync(); }
        lengths.add(n);
        end += n;
        bytes += b.length;
        now.clear();
    }
    /** Ends the track and writes its list. */
    void finish(long lastLength) throws IOException {
        if (!now.isEmpty() && now.get(now.size() - 1).length == 0) now.get(now.size() - 1).length = lastLength;
        flush();
        if (lengths.isEmpty()) throw new IOException("nothing came out of the converter");
        double longest = 1;
        StringBuilder o = new StringBuilder();
        for (int i = 0; i < lengths.size(); i++) {
            double s = (double) lengths.get(i) / scale;
            longest = Math.max(longest, s);
            o.append(String.format(Locale.ROOT, "#EXTINF:%.6f,\n%s\n", s, file(i)));
        }
        put(new File(dir, name + ".m3u8"), ("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:" + (int) Math.ceil(longest) + "\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-MAP:URI=\"" + name + "-start.mp4\"\n" + o + "#EXT-X-ENDLIST\n").getBytes(StandardCharsets.UTF_8));
    }
    boolean finished() { return new File(dir, name + ".m3u8").exists(); }
    long bitsPerSecond() { return end == 0 ? 0 : (long) (bytes * 8.0 * scale / end); }
}
