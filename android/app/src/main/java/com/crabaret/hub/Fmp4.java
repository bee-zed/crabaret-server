package com.crabaret.hub;

import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.*;

/** Writes one track as MP4 pieces: a start file, then pieces that each stand on their own. */
final class Fmp4 {
    /** Pictures are counted in 90000 parts of a second, sound in its own samples */
    static final int VIDEO_SCALE = 90000;
    static final class Sample {
        final byte[] data; final long at; final boolean key; long length;
        Sample(byte[] data, long at, long length, boolean key) { this.data = data; this.at = at; this.length = length; this.key = key; }
    }
    private static final class Out extends ByteArrayOutputStream {
        Out u8(int v) { write(v); return this; }
        Out u16(int v) { return u8(v >> 8).u8(v); }
        Out u32(long v) { return u16((int) (v >> 16)).u16((int) v); }
        Out u64(long v) { return u32(v >> 32).u32(v); }
        Out zero(int n) { while (n-- > 0) write(0); return this; }
        Out all(byte[] b) { write(b, 0, b.length); return this; }
        Out text(String s) { return all(s.getBytes(StandardCharsets.ISO_8859_1)); }
    }
    private static byte[] box(String name, byte[]... in) {
        int n = 8;
        for (byte[] b : in) n += b.length;
        Out o = new Out().u32(n).text(name);
        for (byte[] b : in) o.all(b);
        return o.toByteArray();
    }
    private static Out full(int version, int flags) { return new Out().u32((long) version << 24 | flags); }
    private static Out matrix(Out o) { return o.u32(0x10000).zero(12).u32(0x10000).zero(12).u32(0x40000000); }

    /** The start of an H.264 track. sps and pps come without start codes. */
    static byte[] video(int w, int h, byte[] sps, byte[] pps) {
        Out c = new Out().u8(1).u8(sps[1]).u8(sps[2]).u8(sps[3]).u8(0xFF).u8(0xE1).u16(sps.length).all(sps).u8(1).u16(pps.length).all(pps);
        // High profile also names its colour detail: 4:2:0, 8 bits
        if (sps[1] == 100) c.u8(0xFD).u8(0xF8).u8(0xF8).u8(0);
        byte[] avcc = box("avcC", c.toByteArray());
        byte[] entry = box("avc1", new Out().zero(6).u16(1).zero(16).u16(w).u16(h).u32(0x480000).u32(0x480000).u32(0).u16(1).zero(32).u16(24).u16(0xFFFF).toByteArray(), avcc);
        return start(VIDEO_SCALE, w, h, "vide", "und", box("vmhd", full(0, 1).zero(8).toByteArray()), entry);
    }
    static byte[] audio(int rate, int channels, byte[] config, String lang) {
        byte[] es = new Out().u32(0).u8(3).u8(23 + config.length).u16(1).u8(0).u8(4).u8(15 + config.length).u8(0x40).u8(0x15).zero(3).u32(0).u32(0).u8(5).u8(config.length).all(config).u8(6).u8(1).u8(2).toByteArray();
        byte[] entry = box("mp4a", new Out().zero(6).u16(1).zero(8).u16(channels).u16(16).zero(4).u32((long) rate << 16).toByteArray(), box("esds", es));
        return start(rate, 0, 0, "soun", lang, box("smhd", full(0, 0).zero(4).toByteArray()), entry);
    }
    private static byte[] start(int scale, int w, int h, String kind, String lang, byte[] media, byte[] entry) {
        int l = lang != null && lang.matches("[a-z]{3}") ? (lang.charAt(0) - 96) << 10 | (lang.charAt(1) - 96) << 5 | (lang.charAt(2) - 96) : 0x55C4;
        byte[] none = full(0, 0).u32(0).toByteArray();
        byte[] stbl = box("stbl", box("stsd", full(0, 0).u32(1).toByteArray(), entry), box("stts", none), box("stsc", none), box("stsz", full(0, 0).zero(8).toByteArray()), box("stco", none));
        byte[] minf = box("minf", media, box("dinf", box("dref", full(0, 0).u32(1).toByteArray(), box("url ", full(0, 1).toByteArray()))), stbl);
        byte[] mdia = box("mdia", box("mdhd", full(0, 0).zero(8).u32(scale).u32(0).u16(l).u16(0).toByteArray()), box("hdlr", full(0, 0).u32(0).text(kind).zero(13).toByteArray()), minf);
        byte[] tkhd = box("tkhd", matrix(full(0, 3).zero(8).u32(1).zero(8 + 8).u16(0).u16(0).u16(w == 0 ? 0x100 : 0).u16(0)).u32((long) w << 16).u32((long) h << 16).toByteArray());
        byte[] mvhd = box("mvhd", matrix(full(0, 0).zero(8).u32(1000).u32(0).u32(0x10000).u16(0x100).zero(10)).zero(24).u32(2).toByteArray());
        byte[] moov = box("moov", mvhd, box("trak", tkhd, mdia), box("mvex", box("trex", full(0, 0).u32(1).u32(1).zero(12).toByteArray())));
        byte[] ftyp = box("ftyp", new Out().text("iso6").u32(0).text("iso6cmfcmp41").toByteArray());
        return new Out().all(ftyp).all(moov).toByteArray();
    }
    static byte[] piece(int number, List<Sample> samples) {
        int n = samples.size(), bytes = 0;
        for (Sample s : samples) bytes += s.data.length;
        // moof(8) mfhd(16) traf(8) tfhd(16) tfdt(20) trun(20 + 12 each), then the head of mdat
        int moof = 88 + 12 * n;
        Out run = full(0, 0x000701).u32(n).u32(moof + 8);
        for (Sample s : samples) run.u32(s.length).u32(s.data.length).u32(s.key ? 0x02000000 : 0x01010000);
        byte[] traf = box("traf", box("tfhd", full(0, 0x020000).u32(1).toByteArray()), box("tfdt", full(1, 0).u64(samples.get(0).at).toByteArray()), box("trun", run.toByteArray()));
        Out o = new Out().all(box("moof", box("mfhd", full(0, 0).u32(number).toByteArray()), traf)).u32(8L + bytes).text("mdat");
        for (Sample s : samples) o.all(s.data);
        return o.toByteArray();
    }

    /** Splits what an encoder gives (parts behind start codes) into its parts */
    static List<byte[]> parts(byte[] b) {
        List<byte[]> out = new ArrayList<>();
        int from = -1;
        for (int i = 0; i + 2 < b.length; i++) {
            if (b[i] != 0 || b[i + 1] != 0 || b[i + 2] != 1) continue;
            if (from >= 0) out.add(Arrays.copyOfRange(b, from, i > from && b[i - 1] == 0 ? i - 1 : i));
            from = i + 3;
            i += 2;
        }
        if (from >= 0) out.add(Arrays.copyOfRange(b, from, b.length));
        return out;
    }
    /** One picture as MP4 keeps it: lengths in place of start codes, and without what the start file already says */
    static byte[] picture(byte[] b) {
        Out o = new Out();
        for (byte[] p : parts(b)) {
            int kind = p.length == 0 ? 9 : p[0] & 31;
            if (kind != 7 && kind != 8 && kind != 9) o.u32(p.length).all(p);
        }
        return o.toByteArray();
    }
    static byte[] bytes(ByteBuffer b) { byte[] a = new byte[b.remaining()]; b.duplicate().get(a); return a; }
}
