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
 * Converts a film while somebody watches it: from any piece on, picture and one sound side by side, only a little ahead of the viewer.
 * All pieces lie on one grid (piece n begins at n times the piece length), so pieces made in different runs fit together.
 */
final class LiveConverter {
    interface Watch {
        /** Called often. True ends the work. */
        boolean stop();
        /** The last piece that is wanted for now */
        int until();
        /** Waits until something changes, or a little while */
        void rest() throws InterruptedException;
    }
    /** With no new wish for this long, the chip is given back. A new run begins when the viewer needs more. */
    private static final long IDLE = 30_000;
    /** Chips write the asked key picture a few pictures too early or too late. A quarter of a second early still counts. */
    private static final long EARLY = Fmp4.VIDEO_SCALE / 4;
    private final JSONObject job;
    private final File out;
    private final Watch watch;
    private final double piece, seconds;
    private final int from, count;
    private volatile Exception wrong;
    private volatile boolean idle;
    String report = "";

    LiveConverter(JSONObject job, Watch watch) throws JSONException {
        this.job = job;
        this.watch = watch;
        out = new File(job.getString("output"));
        piece = job.getDouble("pieceSeconds");
        seconds = job.getDouble("seconds");
        from = job.getInt("from");
        count = job.getInt("count");
    }
    private void check() { if (wrong != null || idle || watch.stop()) throw new CancellationException(); }

    void run() throws Exception {
        if (!out.isDirectory() && !out.mkdirs()) throw new IOException("cannot write to " + out);
        JSONObject s = job.optJSONObject("audio");
        Thread t = null;
        if (s != null) {
            t = new Thread(() -> { try { sound(s); } catch (CancellationException e) { /* asked for */ } catch (Exception e) { if (wrong == null) wrong = e; } }, "live-sound");
            t.start();
        }
        try { pictures(); } catch (CancellationException e) { /* asked for, or the sound failed */ } catch (Exception e) { if (wrong == null) wrong = e; }
        if (t != null) t.join();
        if (wrong != null) throw wrong;
    }

    /** One track as pieces on the grid */
    private final class Row {
        final String name;
        final int scale;
        final List<Fmp4.Sample> now = new ArrayList<>();
        int n = from;
        boolean full;
        Row(String name, int scale) { this.name = name; this.scale = scale; }
        long begin(int k) { return Math.round(k * piece * scale); }
        File file(int k) { return new File(out, String.format(Locale.ROOT, "%s-%05d.m4s", name, k)); }
        void put(File f, byte[] b) throws IOException {
            File t = new File(out, name + ".new");
            try (FileOutputStream o = new FileOutputStream(t)) { o.write(b); }
            if (!t.renameTo(f)) throw new IOException("cannot save " + f.getName());
        }
        void start(byte[] init) throws IOException {
            File f = new File(out, name + "-start.mp4");
            if (!f.exists() || !Arrays.equals(java.nio.file.Files.readAllBytes(f.toPath()), init)) put(f, init);
        }
        /** Adds one sample. `slack`: how much earlier than the grid a piece may begin. */
        void add(Fmp4.Sample s, long slack) throws IOException, InterruptedException {
            if (!now.isEmpty()) {
                Fmp4.Sample last = now.get(now.size() - 1);
                last.length = s.at - last.at;
                if (last.length <= 0) throw new IOException("pictures come in the wrong order");
                // The last piece takes everything to the end
                if (s.key && n < count - 1 && s.at >= begin(n + 1) - slack) {
                    flush();
                    // After a late key picture one piece may have been jumped over; its time is in the one before
                    while (n < count - 1 && s.at >= begin(n + 1) - slack) still(s);
                    if (file(n).exists()) { full = true; return; }
                    long since = SystemClock.elapsedRealtime();
                    while (n > watch.until()) { check(); if (SystemClock.elapsedRealtime() - since > IDLE) { idle = true; check(); } watch.rest(); }
                }
            }
            now.add(s);
        }
        void flush() throws IOException { put(file(n++), Fmp4.piece(n, now)); now.clear(); }
        /** A piece that shows one picture, where the film has none */
        void still(Fmp4.Sample key) throws IOException { put(file(n), Fmp4.piece(n + 1, Collections.singletonList(new Fmp4.Sample(key.data, begin(n), begin(n + 1) - begin(n), true)))); n++; }
    }

    // ---- pictures

    private void pictures() throws Exception {
        Row p = new Row("v", Fmp4.VIDEO_SCALE);
        MediaExtractor x = new MediaExtractor();
        MediaCodec dec = null, enc = null;
        Scaler gl = null;
        Surface to = null;
        long began = SystemClock.elapsedRealtime(), first = 0;
        try {
            try { x.setDataSource(job.getString("input")); } catch (IOException e) { throw new Converter.Refused("the phone that runs the server cannot read this file"); }
            int track = -1;
            for (int i = 0; i < x.getTrackCount() && track < 0; i++) if (String.valueOf(x.getTrackFormat(i).getString(MediaFormat.KEY_MIME)).startsWith("video/")) track = i;
            if (track < 0) throw new Converter.Refused("the phone that runs the server does not know this kind of video");
            x.selectTrack(track);
            MediaFormat f = x.getTrackFormat(track);
            if (Converter.number(f, MediaFormat.KEY_ROTATION, 0) != 0) throw new Converter.Refused("turned videos cannot be converted yet");
            int transfer = Converter.number(f, MediaFormat.KEY_COLOR_TRANSFER, 0);
            if (transfer == MediaFormat.COLOR_TRANSFER_ST2084 || transfer == MediaFormat.COLOR_TRANSFER_HLG) throw new Converter.Refused("HDR films cannot be converted yet");
            int[] size = Converter.shape(f, job.getInt("width"), job.getInt("height"));
            double fps = Math.max(1, job.optDouble("fps", 25));
            long slack = Math.round(Fmp4.VIDEO_SCALE / fps / 2), begin = p.begin(from) - slack;
            enc = Converter.encoder(size[0], size[1], (int) Math.round(fps), job.getInt("videoBitsPerSecond"), (int) Math.round(piece));
            to = enc.createInputSurface();
            enc.start();
            gl = new Scaler(to, size[0], size[1], Converter.number(f, MediaFormat.KEY_WIDTH, size[0]) > 2 * size[0]);
            dec = Converter.decoder(f.getString(MediaFormat.KEY_MIME), f);
            Converter.hurry(f);
            dec.configure(f, gl.in, null, 0);
            dec.start();
            if (from > 0) x.seekTo((long) (from * piece * 1e6), MediaExtractor.SEEK_TO_PREVIOUS_SYNC);

            MediaCodec.BufferInfo i = new MediaCodec.BufferInfo();
            boolean fed = false, decoded = false, started = false;
            long last = -1, seen = SystemClock.elapsedRealtime();
            int came = 0, passed = 0, asked = from + 1;
            byte[] sps = null, pps = null;
            Fmp4.Sample key = null;
            Bundle now = new Bundle();
            now.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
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
                    byte[] d = Converter.data(enc, b, i);
                    boolean end = (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0, config = (i.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                    enc.releaseOutputBuffer(b, false);
                    if (d.length > 0 && (sps == null || config)) for (byte[] u : Fmp4.parts(d)) { if (u.length > 3 && (u[0] & 31) == 7) sps = u; else if (u.length > 0 && (u[0] & 31) == 8) pps = u; }
                    if (d.length > 0 && !config) {
                        if (!started) {
                            if (sps == null || pps == null) throw new IOException("the encoder did not describe its video");
                            p.start(Fmp4.video(size[0], size[1], sps, pps));
                            started = true;
                        }
                        Fmp4.Sample s = new Fmp4.Sample(Fmp4.picture(d), Math.round(i.presentationTimeUs * 0.09), 0, (i.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0);
                        if (s.key) key = s;
                        int n = p.n;
                        p.add(s, EARLY);
                        if (p.n > n && first == 0) first = SystemClock.elapsedRealtime();
                        if (p.full) { say(dec, enc, began, first, p.n - from); return; }
                        seen = SystemClock.elapsedRealtime();
                    }
                    if (end) {
                        if (key == null) throw new Converter.Refused("the video chip cannot read this film");
                        if (!p.now.isEmpty()) { p.now.get(p.now.size() - 1).length = 2 * slack; p.flush(); }
                        // The sound may be longer than the picture
                        while (p.n < count) { check(); p.still(key); }
                        say(dec, enc, began, first, p.n - from);
                        return;
                    }
                }
                if (!decoded) {
                    int b = dec.dequeueOutputBuffer(i, moved ? 0 : 10_000);
                    if (b >= 0) {
                        moved = true;
                        came++;
                        boolean end = (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                        long at = Math.round(i.presentationTimeUs * 0.09);
                        boolean use = i.size > 0 && i.presentationTimeUs >= 0 && at >= begin && i.presentationTimeUs > last;
                        if (use && at >= p.begin(asked) - slack) { enc.setParameters(now); while (at >= p.begin(asked) - slack) asked++; }
                        dec.releaseOutputBuffer(b, use);
                        if (use) { last = i.presentationTimeUs; gl.pass(last * 1000); passed++; }
                        if (end) { decoded = true; enc.signalEndOfInputStream(); }
                    }
                }
                if (moved) seen = SystemClock.elapsedRealtime(); else if (SystemClock.elapsedRealtime() - seen > 8_000) throw new IOException("the video chip stopped answering after " + came + " pictures"); else if (decoded) SystemClock.sleep(3);
            }
        } finally {
            Converter.end(dec);
            if (gl != null) gl.close();
            Converter.end(enc);
            if (to != null) to.release();
            x.release();
        }
    }
    private void say(MediaCodec dec, MediaCodec enc, long began, long first, int made) {
        double s = (SystemClock.elapsedRealtime() - began) / 1000.0;
        report = String.format(Locale.ROOT, "%s to %s, pieces from %d, first after %.1f s, %.1f times the speed of watching", dec.getName(), enc.getName(), from, (first - began) / 1000.0, made * piece / Math.max(s, 0.001));
    }

    // ---- sound

    private void sound(JSONObject about) throws Exception {
        MediaExtractor x = new MediaExtractor();
        MediaCodec dec = null, enc = null;
        try {
            x.setDataSource(job.getString("input"));
            int track = Converter.find(x, about);
            x.selectTrack(track);
            MediaFormat f = x.getTrackFormat(track);
            dec = Converter.hearing(f, about);
            if (from > 0) x.seekTo(Math.max(0, (long) ((from * piece - 0.4) * 1e6)), MediaExtractor.SEEK_TO_PREVIOUS_SYNC);
            MediaCodec.BufferInfo i = new MediaCodec.BufferInfo();
            Row p = null;
            int rate = 0, in = 0, to = 0, lead = job.optInt("soundLead", 2), used = 0;
            boolean fed = false, heard = false, closed = false, decimal = false;
            // Samples from the beginning of the film: where the wanted sound begins, and what the encoder has been given before it
            long begin = 0, made = 0, zero = 0, seen = SystemClock.elapsedRealtime();
            byte[] config = null;
            SoundLine line = null;
            ArrayDeque<short[]> waiting = new ArrayDeque<>();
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
                    int b = dec.dequeueOutputBuffer(i, moved ? 0 : 5_000);
                    if (b == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED || b >= 0 && enc == null) {
                        MediaFormat o = dec.getOutputFormat();
                        int r = o.getInteger(MediaFormat.KEY_SAMPLE_RATE), n = o.getInteger(MediaFormat.KEY_CHANNEL_COUNT);
                        if (enc != null && r != rate) throw new Converter.Refused("the sound changes its rate");
                        in = n;
                        decimal = Converter.number(o, MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT) == AudioFormat.ENCODING_PCM_FLOAT;
                        if (enc == null) {
                            rate = r;
                            to = Math.min(2, n);
                            p = new Row("a", rate);
                            // Sound comes in packets of 1024 samples, counted from the beginning of the film in every run
                            begin = (p.begin(from) + 1023) / 1024 * 1024;
                            // The encoder needs a little sound before the first wanted packet
                            zero = Math.max(0, begin - 2048);
                            line = new SoundLine(rate, to, zero, Math.max((long) (seconds * rate), begin + 1024));
                            waiting = line.waiting;
                            MediaFormat a = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, rate, to);
                            a.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC);
                            a.setInteger(MediaFormat.KEY_BIT_RATE, to * 64_000);
                            a.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 1 << 16);
                            enc = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC);
                            try { enc.configure(a, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE); } catch (IllegalArgumentException | IllegalStateException e) { throw new Converter.Refused("sound at " + rate + " Hz cannot be written"); }
                            enc.start();
                        }
                        moved = true;
                    }
                    if (b >= 0) {
                        moved = true;
                        if (i.size > 0) {
                            ByteBuffer d = dec.getOutputBuffer(b);
                            d.position(i.offset).limit(i.offset + i.size);
                            short[] s = Converter.mix(d.slice().order(ByteOrder.nativeOrder()), in, to, decimal);
                            line.put(s, i.presentationTimeUs);
                        }
                        if ((i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
                            heard = true;
                            if (line != null) line.end(true);
                        }
                        dec.releaseOutputBuffer(b, false);
                    }
                }
                if (heard && enc == null) throw new Converter.Refused("the sound is empty");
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
                    byte[] d = Converter.data(enc, b, i);
                    boolean end = (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                    enc.releaseOutputBuffer(b, false);
                    if ((i.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0) config = d;
                    else if (d.length > 0) {
                        if (made == 0) {
                            if (config == null) throw new IOException("the encoder did not describe its sound");
                            p.start(Fmp4.audio(rate, to, config, about.optString("language")));
                        }
                        long at = zero + (made++ - lead) * 1024;
                        if (at >= begin) p.add(new Fmp4.Sample(d, at, 0, true), 0);
                        if (p.full) return;
                    }
                    if (end) {
                        if (!p.now.isEmpty()) { p.now.get(p.now.size() - 1).length = 1024; p.flush(); }
                        return;
                    }
                }
                if (moved) seen = SystemClock.elapsedRealtime(); else if (SystemClock.elapsedRealtime() - seen > 8_000 && (p == null || p.n <= watch.until())) throw new IOException("the sound converter stopped answering"); else SystemClock.sleep(2);
            }
        } finally { Converter.end(dec); Converter.end(enc); x.release(); }
    }

    /** For trying it by hand: CLASSPATH=base.apk app_process / com.crabaret.hub.LiveConverter job.json [pieces] */
    public static void main(String[] a) throws Exception {
        Looper.prepareMainLooper();
        JSONObject job = new JSONObject(new String(java.nio.file.Files.readAllBytes(new File(a[0]).toPath()), StandardCharsets.UTF_8));
        int until = a.length > 1 ? job.getInt("from") + Integer.parseInt(a[1]) - 1 : Integer.MAX_VALUE;
        boolean[] over = {false};
        LiveConverter c = new LiveConverter(job, new Watch() { @Override public boolean stop() { return over[0]; } @Override public int until() { return until; } @Override public void rest() { SystemClock.sleep(20); } });
        long t = SystemClock.elapsedRealtime();
        // Watches the files as the server does
        Thread w = new Thread(() -> {
            File d = new File(job.optString("output"));
            boolean one = false;
            while (!over[0]) {
                SystemClock.sleep(20);
                String n = String.format(Locale.ROOT, "-%05d.m4s", job.optInt("from")), m = String.format(Locale.ROOT, "-%05d.m4s", Math.min(until, job.optInt("count") - 1));
                boolean s = job.has("audio");
                if (!one && new File(d, "v" + n).exists() && (!s || new File(d, "a" + n).exists())) { one = true; System.out.println("first piece after " + (SystemClock.elapsedRealtime() - t) + " ms"); }
                if (new File(d, "v" + m).exists() && (!s || new File(d, "a" + m).exists())) { System.out.println("all pieces after " + (SystemClock.elapsedRealtime() - t) + " ms"); over[0] = true; }
            }
        });
        w.setDaemon(true);
        w.start();
        int code = 0;
        try { c.run(); System.out.println("ended " + c.report); } catch (Throwable e) { e.printStackTrace(System.out); code = 1; }
        SystemClock.sleep(60);
        System.exit(code);
    }
}
