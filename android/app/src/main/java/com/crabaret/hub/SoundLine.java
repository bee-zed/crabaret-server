package com.crabaret.hub;

import java.util.*;

/** Decoded sound on its way to the encoder, without holes or overlaps, so that sound and picture stay together. */
final class SoundLine {
    final ArrayDeque<short[]> waiting = new ArrayDeque<>();
    private final List<short[]> held = new ArrayList<>();
    private final int rate, channels;
    private final long all;
    private boolean placed;
    /** Samples from the beginning of the film up to which there is sound */
    private long given;

    /** @param from the first sample that is wanted, @param all where the film ends */
    SoundLine(int rate, int channels, long from, long all) { this.rate = rate; this.channels = channels; given = from; this.all = all; }

    void put(short[] s, long at) {
        // Decoders take their own delay off the times but cannot go below zero, so the first times may all be 0.
        // What comes with them is placed by the first time that can be trusted.
        if (!placed && at <= 0) { held.add(s); return; }
        settle(Math.round(at * (double) rate / 1e6));
        place(s, Math.round(at * (double) rate / 1e6));
    }
    private void settle(long next) {
        for (short[] h : held) next -= h.length / channels;
        for (short[] h : held) { place(h, next); next += h.length / channels; }
        held.clear();
    }
    private void place(short[] s, long at) {
        long gap = at - given;
        // The first sound is put exactly in its place; later only real gaps count, because times in files are rounded
        long small = placed ? rate / 20 : 0;
        if (gap > small) quiet(Math.min(gap, all - given));
        else if (gap < -small) s = Arrays.copyOfRange(s, (int) Math.min(s.length, -gap * channels), s.length);
        if (s.length == 0) return;
        waiting.add(s);
        given += s.length / channels;
        placed = true;
    }
    /** The film has no more sound. `fill`: silence up to its end, because players wait for sound that long. */
    void end(boolean fill) {
        if (!held.isEmpty()) { long n = 0; for (short[] h : held) n += h.length / channels; settle(n); }
        if (fill) quiet(all - given);
    }
    private void quiet(long samples) {
        if (samples <= 0) return;
        given += samples;
        short[] second = new short[rate * channels];
        for (; samples > 0; samples -= rate) waiting.add(samples >= rate ? second : new short[(int) samples * channels]);
    }
    long given() { return given; }
}
