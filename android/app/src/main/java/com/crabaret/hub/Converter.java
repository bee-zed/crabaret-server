package com.crabaret.hub;

import android.media.*;
import android.os.*;
import android.view.Surface;
import java.io.*;
import java.nio.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.CancellationException;
import org.json.*;

/**
 * Makes a smaller version of a film with the phone's own video chip, as HLS pieces: H.264 pictures and AAC sound.
 * It can stop at any moment and goes on later from the last finished piece. It knows files only, not which module asked.
 */
final class Converter {
    /** The film can never be converted on this phone, so trying again is of no use */
    static final class Refused extends IOException {
        /** For the messages of the server: what the phone saw and tried */
        final String seen;
        /** Only this sound is in the way; another one of the film may work */
        final boolean sound;
        Refused(String s) { this(s, "", false); }
        Refused(String s, String seen, boolean sound) { super(s); this.seen = seen; this.sound = sound; }
    }
    interface Watch { /** Called often. True ends the work. */ boolean stop(); void at(double part); }
    private static final class Again extends IOException { }
    private static final long WAIT = 10_000;

    private final JSONObject job;
    private final File out;
    private final String input;
    private final Watch watch;
    private final double piece;
    /** What was used and how fast it went, for the messages */
    String report = "";

    Converter(JSONObject job, Watch watch) throws JSONException {
        this.job = job;
        this.watch = watch;
        input = job.getString("input");
        out = new File(job.getString("output"));
        piece = job.optDouble("pieceSeconds", 6);
    }
    /** Part of the whole work that is behind us, and the part the present track stands for */
    private double before, share = 1;
    private void at(double part) { watch.at(before + share * Math.max(0, Math.min(1, part))); }
    private void check() { if (watch.stop()) throw new CancellationException(); }

    void run() throws Exception {
        long began = SystemClock.elapsedRealtime();
        if (!out.isDirectory() && !out.mkdirs()) throw new IOException("cannot write to " + out);
        MediaExtractor x = new MediaExtractor();
        int picture = -1;
        try {
            x.setDataSource(input);
            for (int i = 0; i < x.getTrackCount(); i++) {
                MediaFormat f = x.getTrackFormat(i);
                String m = f.getString(MediaFormat.KEY_MIME);
                if (m == null) continue;
                if (m.startsWith("video/") && picture < 0) picture = i;
            }
        } catch (IOException e) { throw new Refused("the phone that runs the server cannot read this file"); } finally { x.release(); }
        if (picture < 0) throw new Refused("the phone that runs the server does not know this kind of video");

        // Sound first: it is quick, and a film without sound the phone understands is refused before the long part
        JSONArray want = job.optJSONArray("audio"), done = new JSONArray();
        StringBuilder media = new StringBuilder();
        boolean first = true;
        long loudest = 0;
        // Pictures take about as long as two tracks of sound
        int tracks = want == null ? 0 : want.length();
        share = 1.0 / (tracks + 2);
        Refused why = null;
        for (int n = 0; want != null && n < want.length(); n++) {
            JSONObject w = want.getJSONObject(n);
            before = n * share;
            at(0);
            Pieces p;
            try { p = sound("a" + n, w); } catch (Refused e) { why = e; continue; }
            String lang = w.optString("language");
            media.append("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"sound\",NAME=\"Sound ").append(done.length() + 1).append('"').append(lang.matches("[a-z]{2,3}") ? ",LANGUAGE=\"" + lang + '"' : "").append(first ? ",DEFAULT=YES" : ",DEFAULT=NO").append(",AUTOSELECT=YES,CHANNELS=\"2\",URI=\"a").append(n).append(".m3u8\"\n");
            loudest = Math.max(loudest, p.bitsPerSecond());
            done.put(w.getInt("index"));
            first = false;
        }
        if (want != null && want.length() > 0 && done.length() == 0) throw why;

        before = tracks * share;
        share = 1 - before;
        Pieces v;
        try { v = pictures(picture); } catch (Again e) { v = pictures(picture); }
        byte[] init = java.nio.file.Files.readAllBytes(new File(out, "v-start.mp4").toPath());
        int c = new String(init, StandardCharsets.ISO_8859_1).indexOf("avcC") + 5;
        String codec = String.format(Locale.ROOT, "avc1.%02x%02x%02x", init[c], init[c + 1], init[c + 2]);
        report += String.format(Locale.ROOT, ", %.0f s with the sound", (SystemClock.elapsedRealtime() - began) / 1000.0);
        String made = wide + "x" + high;
        Pieces.put(new File(out, "tracks.json"), new JSONObject().put("audio", done).toString().getBytes(StandardCharsets.UTF_8));
        // Last, because the film is offered as soon as this file is there
        Pieces.put(new File(out, "master.m3u8"), ("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n" + media + "#EXT-X-STREAM-INF:BANDWIDTH=" + (long) ((v.bitsPerSecond() + loudest) * 1.4) + ",AVERAGE-BANDWIDTH=" + (v.bitsPerSecond() + loudest)
            + ",RESOLUTION=" + made + ",CODECS=\"" + codec + (done.length() > 0 ? ",mp4a.40.2\",AUDIO=\"sound\"" : "\"") + "\nv.m3u8\n").getBytes(StandardCharsets.UTF_8));
    }

    // ---- pictures

    private int wide, high;
    /** Old discs keep pictures narrower than they are shown. The new version has square points, so it gets the shape people see. */
    private void shape(MediaFormat f) throws JSONException { int[] s = shape(f, job.getInt("width"), job.getInt("height")); wide = s[0]; high = s[1]; }
    static int[] shape(MediaFormat f, int wide, int high) {
        double w = number(f, MediaFormat.KEY_WIDTH, wide), h = number(f, MediaFormat.KEY_HEIGHT, high), k = 1;
        int a = number(f, "sar-width", 0), b = number(f, "sar-height", 0), c = number(f, "display-width", 0), d = number(f, "display-height", 0);
        if (a > 0 && b > 0) k = (double) a / b; else if (c > 0 && d > 0) k = c * h / (d * w);
        if (k < 0.3 || k > 3 || Math.abs(k - 1) < 0.02) return new int[] {wide, high};
        double fit = Math.min(1, 1280 / (wide * k));
        return new int[] {(int) Math.round(wide * k * fit / 2) * 2, (int) Math.round(high * fit / 2) * 2};
    }
    private Pieces pictures(int track) throws Exception {
        Pieces p = new Pieces(out, "v", Fmp4.VIDEO_SCALE, piece);
        MediaExtractor x = new MediaExtractor();
        if (p.finished()) { try { x.setDataSource(input); shape(x.getTrackFormat(track)); return p; } finally { x.release(); } }
        MediaCodec dec = null, enc = null;
        Scaler gl = null;
        Surface to = null;
        long began = SystemClock.elapsedRealtime();
        int came = 0, passed = 0, went = 0;
        try {
            x.setDataSource(input);
            x.selectTrack(track);
            MediaFormat f = x.getTrackFormat(track);
            String mime = f.getString(MediaFormat.KEY_MIME);
            if (number(f, MediaFormat.KEY_ROTATION, 0) != 0) throw new Refused("turned videos cannot be converted yet");
            int transfer = number(f, MediaFormat.KEY_COLOR_TRANSFER, 0);
            if (transfer == MediaFormat.COLOR_TRANSFER_ST2084 || transfer == MediaFormat.COLOR_TRANSFER_HLG) throw new Refused("HDR films cannot be converted yet");
            shape(f);
            int w = wide, h = high, fps = Math.max(1, (int) Math.round(job.optDouble("fps", 25)));
            int bits = job.getInt("videoBitsPerSecond");
            long goOn = p.end;

            enc = encoder(w, h, fps, bits, 2);
            to = enc.createInputSurface();
            enc.start();
            gl = new Scaler(to, w, h, number(f, MediaFormat.KEY_WIDTH, w) > 2 * w);
            dec = decoder(mime, f);
            hurry(f);
            dec.configure(f, gl.in, null, 0);
            dec.start();
            if (goOn > 0) x.seekTo(goOn * 100 / 9, MediaExtractor.SEEK_TO_PREVIOUS_SYNC);

            MediaCodec.BufferInfo i = new MediaCodec.BufferInfo();
            boolean fed = false, decoded = false, started = false;
            long length = job.optLong("seconds", 1) * 1_000_000, last = -1, seen = SystemClock.elapsedRealtime();
            byte[] sps = null, pps = null;
            while (true) {
                check();
                boolean moved = false;
                if (!fed) {
                    int b = dec.dequeueInputBuffer(0);
                    if (b >= 0) {
                        int n = x.readSampleData(dec.getInputBuffer(b), 0);
                        if (n < 0) { dec.queueInputBuffer(b, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM); fed = true; } else { dec.queueInputBuffer(b, 0, n, x.getSampleTime(), 0); x.advance(); }
                        moved = true;
                    }
                }
                for (int b; (b = enc.dequeueOutputBuffer(i, 0)) != MediaCodec.INFO_TRY_AGAIN_LATER; ) {
                    moved = true;
                    if (b < 0) continue;
                    byte[] d = data(enc, b, i);
                    boolean end = (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0, key = (i.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0;
                    enc.releaseOutputBuffer(b, false);
                    if (d.length > 0 && (sps == null || (i.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0)) for (byte[] u : Fmp4.parts(d)) { if (u.length > 3 && (u[0] & 31) == 7) sps = u; else if (u.length > 0 && (u[0] & 31) == 8) pps = u; }
                    if (d.length > 0 && (i.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                        if (!started) {
                            if (sps == null || pps == null) throw new IOException("the encoder did not describe its video");
                            if (!p.start(Fmp4.video(w, h, sps, pps))) throw new Again();
                            started = true;
                        }
                        p.add(new Fmp4.Sample(Fmp4.picture(d), Math.round(i.presentationTimeUs * 0.09), 0, key));
                        went++;
                    }
                    if (end) {
                        if (passed == 0 && goOn == 0) throw new Refused("the video chip cannot read this film");
                        if (went != passed) throw new IOException("pictures were lost: " + passed + " in, " + went + " out");
                        p.finish(Fmp4.VIDEO_SCALE / fps);
                        double s = (SystemClock.elapsedRealtime() - began) / 1000.0;
                        report = String.format(Locale.ROOT, "%s to %s, %dx%d, %d pictures in %.0f s (%.0f a second)", dec.getName(), enc.getName(), w, h, went, s, went / Math.max(s, 0.001));
                        return p;
                    }
                }
                if (!decoded) {
                    int b = dec.dequeueOutputBuffer(i, moved ? 0 : WAIT);
                    if (b >= 0) {
                        moved = true;
                        came++;
                        boolean end = (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                        // After an interruption the decoder has to begin at an earlier key picture; what is already there is skipped
                        boolean use = i.size > 0 && i.presentationTimeUs >= 0 && Math.round(i.presentationTimeUs * 0.09) >= goOn && i.presentationTimeUs > last;
                        dec.releaseOutputBuffer(b, use);
                        if (use) {
                            last = i.presentationTimeUs;
                            gl.pass(last * 1000);
                            passed++;
                            if (passed % 48 == 0) at((double) last / length);
                        }
                        if (end) { decoded = true; enc.signalEndOfInputStream(); }
                    }
                }
                if (moved) seen = SystemClock.elapsedRealtime(); else if (SystemClock.elapsedRealtime() - seen > 20_000) throw new IOException("the video chip stopped answering after " + came + " pictures");
                else if (decoded) SystemClock.sleep(5);
            }
        } finally {
            end(dec);
            if (gl != null) gl.close();
            end(enc);
            if (to != null) to.release();
            x.release();
        }
    }
    static MediaCodec encoder(int w, int h, int fps, int bits, int keySeconds) throws IOException {
        for (boolean high : new boolean[] {true, false}) for (String name : names("video/avc", true, true)) {
            MediaCodec c = null;
            try {
                c = MediaCodec.createByCodecName(name);
                MediaCodecInfo.CodecCapabilities can = c.getCodecInfo().getCapabilitiesForType("video/avc");
                if (!can.getVideoCapabilities().isSizeSupported(w, h)) { c.release(); continue; }
                MediaFormat f = MediaFormat.createVideoFormat("video/avc", w, h);
                f.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
                f.setInteger(MediaFormat.KEY_BIT_RATE, bits);
                f.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
                f.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, keySeconds);
                if (can.getEncoderCapabilities().isBitrateModeSupported(MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR)) f.setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR);
                hurry(f);
                if (high) { f.setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileHigh); f.setInteger(MediaFormat.KEY_LEVEL, MediaCodecInfo.CodecProfileLevel.AVCLevel4); }
                f.setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709);
                f.setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED);
                f.setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO);
                c.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                return c;
            } catch (IllegalArgumentException | IllegalStateException e) { if (c != null) c.release(); }
        }
        throw new Refused("the phone that runs the server has no video chip that can write " + w + "x" + h);
    }
    /** Chips run at the speed of playing unless asked. Being done sooner also lets them rest sooner. */
    static void hurry(MediaFormat f) { f.setInteger(MediaFormat.KEY_OPERATING_RATE, 240); f.setInteger(MediaFormat.KEY_PRIORITY, 1); }
    /** The sound the server means. The phone leaves out tracks it does not know, so it is the n-th of its kind. */
    static int find(MediaExtractor x, JSONObject about) throws JSONException, Refused {
        List<Integer> all = new ArrayList<>();
        StringBuilder seen = new StringBuilder();
        int skip = about.optInt("sameBefore");
        for (int i = 0; i < x.getTrackCount(); i++) {
            MediaFormat f = x.getTrackFormat(i);
            String m = String.valueOf(f.getString(MediaFormat.KEY_MIME));
            seen.append(seen.length() > 0 ? ", " : "").append(m);
            if (!m.startsWith("audio/")) continue;
            all.add(i);
            if (m.equalsIgnoreCase(about.getString("mime")) && skip-- == 0) return i;
        }
        // Some phones have a name of their own for a kind of sound. With no track left out, the place says which one it is; otherwise it could be another language.
        int place = about.optInt("place", -1);
        if (place >= 0 && place < all.size() && all.size() == about.optInt("sounds")) return all.get(place);
        throw new Refused("the phone that runs the server does not find the " + kind(about) + " in this file", "it sees " + (seen.length() > 0 ? seen : "nothing") + "; wanted " + about.getString("mime") + ", sound " + (place + 1) + " of " + about.optInt("sounds"), true);
    }
    private static String kind(JSONObject about) { String s = about.optString("codec"); return s.isEmpty() ? "sound" : s.toUpperCase(Locale.ROOT) + " sound"; }
    /** A decoder for this sound, already started. What a phone says about its decoders is not always right, so each one is tried. */
    static MediaCodec hearing(MediaFormat f, JSONObject about) throws Refused {
        String mime = String.valueOf(f.getString(MediaFormat.KEY_MIME));
        Set<String> l = new LinkedHashSet<>();
        MediaCodecList have = new MediaCodecList(MediaCodecList.REGULAR_CODECS);
        try { String best = have.findDecoderForFormat(f); if (best != null) l.add(best); } catch (IllegalArgumentException e) { /* it does not understand the description; the list below remains */ }
        for (MediaCodecInfo c : have.getCodecInfos()) if (!c.isEncoder() && !c.getName().endsWith(".secure")) for (String t : c.getSupportedTypes()) if (t.equalsIgnoreCase(mime)) l.add(c.getName());
        // A name of the phone's own, such as eac3-joc, for a sound that the usual decoder knows as well
        String usual = about.optString("mime", mime);
        if (l.isEmpty() && !usual.equalsIgnoreCase(mime)) {
            f.setString(MediaFormat.KEY_MIME, usual);
            for (MediaCodecInfo c : have.getCodecInfos()) if (!c.isEncoder() && !c.getName().endsWith(".secure")) for (String t : c.getSupportedTypes()) if (t.equalsIgnoreCase(usual)) l.add(c.getName());
        }
        StringBuilder tried = new StringBuilder();
        for (String name : l) {
            MediaCodec c = null;
            try {
                c = MediaCodec.createByCodecName(name);
                c.configure(f, null, null, 0);
                c.start();
                return c;
            } catch (IOException | RuntimeException e) {
                if (c != null) c.release();
                tried.append("; ").append(name).append(": ").append(e);
            }
        }
        String seen = mime + ", " + number(f, MediaFormat.KEY_CHANNEL_COUNT, 0) + " channels, " + number(f, MediaFormat.KEY_SAMPLE_RATE, 0) + " Hz, profile " + number(f, MediaFormat.KEY_AAC_PROFILE, number(f, MediaFormat.KEY_PROFILE, 0)) + (l.isEmpty() ? "; no decoder" : tried);
        throw new Refused(l.isEmpty() ? "the phone that runs the server has no decoder for " + kind(about) : "the decoder for " + kind(about) + " does not start on the phone that runs the server", seen, true);
    }
    static MediaCodec decoder(String mime, MediaFormat f) throws IOException {
        MediaFormat plain = MediaFormat.createVideoFormat(mime, number(f, MediaFormat.KEY_WIDTH, 0), number(f, MediaFormat.KEY_HEIGHT, 0));
        // A chip if there is one. If not, the processor: slower and warmer, but better than no film (AV1 on phones from before about 2021).
        List<String> l = names(mime, false, true);
        l.addAll(names(mime, false, false));
        for (String name : l) {
            MediaCodec c = MediaCodec.createByCodecName(name);
            if (c.getCodecInfo().getCapabilitiesForType(mime).isFormatSupported(plain)) return c;
            c.release();
        }
        throw new Refused("the phone that runs the server cannot read this kind of video (" + mime.replace("video/", "") + ")");
    }
    /** What the phone has for this kind of video, on chips or on the processor; the phone lists the best first */
    private static List<String> names(String mime, boolean encoder, boolean chips) {
        List<String> l = new ArrayList<>();
        for (MediaCodecInfo c : new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos()) {
            if (c.isEncoder() != encoder || !Arrays.asList(c.getSupportedTypes()).contains(mime)) continue;
            String n = c.getName().toLowerCase(Locale.ROOT);
            boolean chip = Build.VERSION.SDK_INT >= 29 ? c.isHardwareAccelerated() : !n.startsWith("omx.google.") && !n.startsWith("c2.android.") && !n.contains(".sw.");
            if (chip == chips && !n.endsWith(".secure")) l.add(c.getName());
        }
        return l;
    }
    static int number(MediaFormat f, String k, int other) { return f.containsKey(k) ? f.getInteger(k) : other; }
    static byte[] data(MediaCodec c, int b, MediaCodec.BufferInfo i) {
        byte[] d = new byte[i.size];
        ByteBuffer o = c.getOutputBuffer(b);
        o.position(i.offset);
        o.get(d);
        return d;
    }
    static void end(MediaCodec c) {
        if (c == null) return;
        try { c.stop(); } catch (IllegalStateException e) { /* it had failed */ }
        c.release();
    }

    // ---- sound

    private Pieces sound(String name, JSONObject about) throws Exception {
        Pieces p = new Pieces(out, name, 1, piece);
        if (p.finished()) return p;
        // Sound takes little time, so it always starts from the beginning
        for (File f : Objects.requireNonNull(out.listFiles((d, n) -> n.startsWith(name + "-") || n.startsWith(name + ".")))) if (!f.delete()) throw new IOException("cannot replace " + f.getName());
        MediaExtractor x = new MediaExtractor();
        try {
            x.setDataSource(input);
            int track = find(x, about);
            x.selectTrack(track);
            MediaFormat f = x.getTrackFormat(track);
            byte[] c = f.containsKey("csd-0") ? Fmp4.bytes(f.getByteBuffer("csd-0")) : new byte[0];
            // Plain AAC in stereo is what we would make, so it is taken over as it is
            if (MediaFormat.MIMETYPE_AUDIO_AAC.equals(f.getString(MediaFormat.KEY_MIME)) && f.getInteger(MediaFormat.KEY_CHANNEL_COUNT) <= 2 && c.length == 2 && c[0] >> 3 == 2) return copy(x, f, c, name, about);
            return encode(x, f, name, about);
        } finally { x.release(); }
    }
    private Pieces copy(MediaExtractor x, MediaFormat f, byte[] config, String name, JSONObject about) throws IOException {
        int rate = f.getInteger(MediaFormat.KEY_SAMPLE_RATE);
        Pieces p = new Pieces(out, name, rate, piece);
        p.start(Fmp4.audio(rate, f.getInteger(MediaFormat.KEY_CHANNEL_COUNT), config, about.optString("language")));
        ByteBuffer b = ByteBuffer.allocate(1 << 16);
        long at = Long.MIN_VALUE, early = number(f, "encoder-delay", 0);
        for (int n; (n = x.readSampleData(b, 0)) >= 0; x.advance()) {
            check();
            // Some silence the first encoder put in front is not part of the film
            long t = Math.round(x.getSampleTime() * (double) rate / 1e6) - early;
            // Times in the file are rounded; the sound itself counts exactly. Real gaps are kept.
            if (at == Long.MIN_VALUE || Math.abs(t - at) > rate / 10) { if (at != Long.MIN_VALUE && t < at) continue; at = t; }
            if (at < 0) { at += 1024; continue; }
            byte[] d = new byte[n];
            b.position(0);
            b.get(d);
            b.clear();
            p.add(new Fmp4.Sample(d, at, 0, true));
            at += 1024;
        }
        p.finish(1024);
        return p;
    }
    private Pieces encode(MediaExtractor x, MediaFormat f, String name, JSONObject about) throws Exception {
        MediaCodec dec = null, enc = null;
        try {
            dec = hearing(f, about);
            MediaCodec.BufferInfo i = new MediaCodec.BufferInfo();
            Pieces p = null;
            int rate = 0, in = 0, to = 0, lead = 0;
            boolean fed = false, heard = false, closed = false, decimal = false;
            // Packets that came out of the encoder
            long made = 0, seen = SystemClock.elapsedRealtime();
            byte[] config = null;
            SoundLine line = null;
            ArrayDeque<short[]> waiting = new ArrayDeque<>();
            int used = 0, turns = 0;
            double length = Math.max(1, job.optLong("seconds", 1));
            while (true) {
                check();
                boolean moved = false;
                if (!fed) {
                    int b = dec.dequeueInputBuffer(0);
                    if (b >= 0) {
                        int n = x.readSampleData(dec.getInputBuffer(b), 0);
                        if (n < 0) { dec.queueInputBuffer(b, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM); fed = true; } else { dec.queueInputBuffer(b, 0, n, x.getSampleTime(), 0); x.advance(); }
                        moved = true;
                    }
                }
                if (!heard && waiting.size() < 8) {
                    int b = dec.dequeueOutputBuffer(i, enc == null && !moved ? WAIT : 0);
                    if (b == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED || b >= 0 && enc == null) {
                        MediaFormat o = dec.getOutputFormat();
                        int r = o.getInteger(MediaFormat.KEY_SAMPLE_RATE), n = o.getInteger(MediaFormat.KEY_CHANNEL_COUNT);
                        if (enc != null && r != rate) throw new Refused("the sound changes its rate");
                        in = n;
                        decimal = number(o, MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT) == AudioFormat.ENCODING_PCM_FLOAT;
                        if (enc == null) {
                            rate = r;
                            to = Math.min(2, n);
                            // Ten hours at most, in case a file states nonsense
                            line = new SoundLine(rate, to, 0, 36_000L * rate);
                            waiting = line.waiting;
                            MediaFormat a = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, rate, to);
                            a.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC);
                            a.setInteger(MediaFormat.KEY_BIT_RATE, to * 64_000);
                            a.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 1 << 16);
                            enc = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC);
                            try { enc.configure(a, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE); } catch (IllegalArgumentException | IllegalStateException e) { throw new Refused("sound at " + rate + " Hz cannot be written"); }
                            enc.start();
                        }
                        moved = true;
                    }
                    if (b >= 0) {
                        moved = true;
                        if (i.size > 0) {
                            ByteBuffer d = dec.getOutputBuffer(b);
                            d.position(i.offset).limit(i.offset + i.size);
                            short[] s = mix(d.slice().order(ByteOrder.nativeOrder()), in, to, decimal);
                            line.put(s, i.presentationTimeUs);
                        }
                        if (++turns % 100 == 0) at(line == null ? 0 : line.given() / (rate * length));
                        if ((i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) { heard = true; if (line != null) line.end(false); }
                        dec.releaseOutputBuffer(b, false);
                    }
                }
                if (enc != null && !closed && (heard || !waiting.isEmpty())) {
                    int b = enc.dequeueInputBuffer(0);
                    if (b >= 0) {
                        moved = true;
                        ShortBuffer d = enc.getInputBuffer(b).order(ByteOrder.nativeOrder()).asShortBuffer();
                        int n = 0;
                        while (!waiting.isEmpty() && d.remaining() >= to) {
                            short[] s = waiting.peek();
                            int k = Math.min(d.remaining() / to * to, s.length - used);
                            d.put(s, used, k);
                            used += k;
                            n += k;
                            if (used == s.length) { waiting.poll(); used = 0; }
                        }
                        closed = heard && waiting.isEmpty();
                        enc.queueInputBuffer(b, 0, n * 2, 0, closed ? MediaCodec.BUFFER_FLAG_END_OF_STREAM : 0);
                    }
                }
                if (enc != null) for (int b; (b = enc.dequeueOutputBuffer(i, 0)) != MediaCodec.INFO_TRY_AGAIN_LATER; ) {
                    moved = true;
                    if (b < 0) { if (b == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED && enc.getOutputFormat().containsKey("csd-0")) config = Fmp4.bytes(enc.getOutputFormat().getByteBuffer("csd-0")); continue; }
                    byte[] d = data(enc, b, i);
                    boolean end = (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                    enc.releaseOutputBuffer(b, false);
                    if ((i.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0) config = d;
                    else if (d.length > 0) {
                        if (p == null) {
                            if (config == null) throw new IOException("the encoder did not describe its sound");
                            p = new Pieces(out, name, rate, piece);
                            p.start(Fmp4.audio(rate, to, config, about.optString("language")));
                            lead = job.optInt("soundLead", 2);
                        }
                        // The encoder puts some silence before the sound; without this the sound would come late
                        if (made >= lead) p.add(new Fmp4.Sample(d, (made - lead) * 1024, 0, true));
                        made++;
                    }
                    if (end) {
                        if (p == null) throw new Refused("the sound is empty");
                        p.finish(1024);
                        return p;
                    }
                }
                if (moved) seen = SystemClock.elapsedRealtime(); else if (SystemClock.elapsedRealtime() - seen > 20_000) throw new IOException("the sound converter stopped answering"); else SystemClock.sleep(2);
            }
        } finally { end(dec); end(enc); }
    }
    /** Many channels become two. Speech comes from the middle one, so it is kept strong. */
    static short[] mix(ByteBuffer d, int in, int to, boolean decimal) {
        int n = d.remaining() / (decimal ? 4 : 2) / in;
        short[] s = new short[n * to];
        float[] v = new float[in];
        for (int k = 0; k < n; k++) {
            for (int c = 0; c < in; c++) v[c] = decimal ? d.getFloat() * 32767f : d.getShort();
            float l = v[0], r = in > 1 ? v[1] : l;
            if (in >= 6) { l = 0.5f * (v[0] + 0.707f * v[2] + 0.707f * v[4]); r = 0.5f * (v[1] + 0.707f * v[2] + 0.707f * v[5]); if (in >= 8) { l += 0.35f * v[6]; r += 0.35f * v[7]; } }
            s[k * to] = (short) Math.max(-32768, Math.min(32767, l));
            if (to > 1) s[k * to + 1] = (short) Math.max(-32768, Math.min(32767, r));
        }
        return s;
    }

    /** For trying it by hand: CLASSPATH=base.apk app_process / com.crabaret.hub.Converter job.json [seconds until it stops]
     *  The job is in a file, because Samsung's Android 11 crashes when a program with long arguments uses an encoder. */
    public static void main(String[] a) throws Exception {
        Looper.prepareMainLooper();
        long until = a.length > 1 ? SystemClock.elapsedRealtime() + (long) (Double.parseDouble(a[1]) * 1000) : Long.MAX_VALUE;
        long t = SystemClock.elapsedRealtime();
        Converter c = new Converter(new JSONObject(new String(java.nio.file.Files.readAllBytes(new File(a[0]).toPath()), StandardCharsets.UTF_8)), new Watch() { @Override public boolean stop() { return SystemClock.elapsedRealtime() > until; } @Override public void at(double p) { } });
        int code = 0;
        try { c.run(); System.out.println("done in " + (SystemClock.elapsedRealtime() - t) + " ms: " + c.report); } catch (CancellationException e) { System.out.println("stopped"); } catch (Throwable e) { e.printStackTrace(System.out); code = 1; }
        System.exit(code);
    }
}
