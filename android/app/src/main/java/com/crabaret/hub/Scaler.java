package com.crabaret.hub;

import android.graphics.SurfaceTexture;
import android.opengl.*;
import android.os.*;
import android.view.Surface;
import java.io.IOException;
import java.nio.*;

/** Takes decoded pictures and hands them to the encoder in another size. The graphics processor does it; pictures never pass through ordinary memory. */
final class Scaler implements AutoCloseable {
    private static final String CORNERS = "attribute vec2 p; uniform mat4 m; uniform vec2 d; varying vec2 a, b, c, e;"
        + "vec2 at(vec2 o) { return (m * vec4(p * 0.5 + 0.5 + o, 0.0, 1.0)).xy; }"
        + "void main() { gl_Position = vec4(p, 0.0, 1.0); a = at(vec2(-d.x, -d.y)); b = at(vec2(d.x, -d.y)); c = at(vec2(-d.x, d.y)); e = at(d); }";
    private static final String CORNERS_ONE = "attribute vec2 p; uniform mat4 m; varying vec2 a; void main() { gl_Position = vec4(p, 0.0, 1.0); a = (m * vec4(p * 0.5 + 0.5, 0.0, 1.0)).xy; }";
    private static final String COLOURS_ONE = "#extension GL_OES_EGL_image_external : require\nprecision mediump float; uniform samplerExternalOES s; varying highp vec2 a; void main() { gl_FragColor = texture2D(s, a); }";
    // Four samples for each new picture point, so that fine lines do not flicker when a film is made less than half as wide.
    // Otherwise one is enough, since it already blends its neighbours; on an old phone that is much faster.
    private static final String COLOURS = "#extension GL_OES_EGL_image_external : require\nprecision mediump float; uniform samplerExternalOES s; varying highp vec2 a, b, c, e;"
        + "void main() { gl_FragColor = 0.25 * (texture2D(s, a) + texture2D(s, b) + texture2D(s, c) + texture2D(s, e)); }";
    private EGLDisplay display = EGL14.EGL_NO_DISPLAY;
    private EGLContext context = EGL14.EGL_NO_CONTEXT;
    private EGLSurface target = EGL14.EGL_NO_SURFACE;
    private final HandlerThread bell = new HandlerThread("pictures");
    private final Object lock = new Object();
    private final float[] turn = new float[16];
    private final int place;
    private SurfaceTexture source;
    private boolean ready;
    final Surface in;

    Scaler(Surface out, int w, int h, boolean four) throws IOException {
        try {
            display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
            int[] v = new int[2], n = new int[1];
            check(EGL14.eglInitialize(display, v, 0, v, 1), "display");
            EGLConfig[] c = new EGLConfig[1];
            check(EGL14.eglChooseConfig(display, new int[] {EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGLExt.EGL_RECORDABLE_ANDROID, 1, EGL14.EGL_NONE}, 0, c, 0, 1, n, 0) && n[0] > 0, "configuration");
            context = EGL14.eglCreateContext(display, c[0], EGL14.EGL_NO_CONTEXT, new int[] {EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE}, 0);
            check(context != EGL14.EGL_NO_CONTEXT, "context");
            target = EGL14.eglCreateWindowSurface(display, c[0], out, new int[] {EGL14.EGL_NONE}, 0);
            check(target != EGL14.EGL_NO_SURFACE, "surface");
            check(EGL14.eglMakeCurrent(display, target, target, context), "start");
            int p = GLES20.glCreateProgram();
            for (int k : new int[] {GLES20.GL_VERTEX_SHADER, GLES20.GL_FRAGMENT_SHADER}) {
                int s = GLES20.glCreateShader(k);
                GLES20.glShaderSource(s, k == GLES20.GL_VERTEX_SHADER ? four ? CORNERS : CORNERS_ONE : four ? COLOURS : COLOURS_ONE);
                GLES20.glCompileShader(s);
                GLES20.glAttachShader(p, s);
            }
            GLES20.glLinkProgram(p);
            GLES20.glGetProgramiv(p, GLES20.GL_LINK_STATUS, n, 0);
            check(n[0] == 1, "program " + GLES20.glGetProgramInfoLog(p));
            GLES20.glUseProgram(p);
            FloatBuffer q = ByteBuffer.allocateDirect(32).order(ByteOrder.nativeOrder()).asFloatBuffer();
            q.put(new float[] {-1, -1, 1, -1, -1, 1, 1, 1}).position(0);
            int at = GLES20.glGetAttribLocation(p, "p");
            GLES20.glEnableVertexAttribArray(at);
            GLES20.glVertexAttribPointer(at, 2, GLES20.GL_FLOAT, false, 0, q);
            if (four) GLES20.glUniform2f(GLES20.glGetUniformLocation(p, "d"), 0.25f / w, 0.25f / h);
            place = GLES20.glGetUniformLocation(p, "m");
            GLES20.glViewport(0, 0, w, h);
            int[] t = new int[1];
            GLES20.glGenTextures(1, t, 0);
            GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, t[0]);
            for (int k : new int[] {GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_TEXTURE_MAG_FILTER}) GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, k, GLES20.GL_LINEAR);
            for (int k : new int[] {GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_TEXTURE_WRAP_T}) GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, k, GLES20.GL_CLAMP_TO_EDGE);
            source = new SurfaceTexture(t[0]);
            bell.start();
            source.setOnFrameAvailableListener(s -> { synchronized (lock) { ready = true; lock.notifyAll(); } }, new Handler(bell.getLooper()));
            in = new Surface(source);
        } catch (IOException | RuntimeException e) { close(); throw e; }
    }
    private static void check(boolean ok, String what) throws IOException { if (!ok) throw new IOException("the graphics processor cannot be used (" + what + ", " + EGL14.eglGetError() + ")"); }

    /** Waits for the picture the decoder has just released, and passes it on. One at a time, because an unread picture would be replaced by the next. */
    void pass(long nanos) throws IOException, InterruptedException {
        synchronized (lock) {
            long until = SystemClock.elapsedRealtime() + 5000;
            while (!ready) {
                long left = until - SystemClock.elapsedRealtime();
                if (left <= 0) throw new IOException("the decoder stopped giving pictures");
                lock.wait(left);
            }
            ready = false;
        }
        source.updateTexImage();
        source.getTransformMatrix(turn);
        GLES20.glUniformMatrix4fv(place, 1, false, turn, 0);
        GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4);
        EGLExt.eglPresentationTimeANDROID(display, target, nanos);
        check(EGL14.eglSwapBuffers(display, target), "picture");
    }
    @Override public void close() {
        if (in != null) in.release();
        if (source != null) source.release();
        bell.quit();
        if (display == EGL14.EGL_NO_DISPLAY) return;
        EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        if (target != EGL14.EGL_NO_SURFACE) EGL14.eglDestroySurface(display, target);
        if (context != EGL14.EGL_NO_CONTEXT) EGL14.eglDestroyContext(display, context);
        EGL14.eglReleaseThread();
        EGL14.eglTerminate(display);
        display = EGL14.EGL_NO_DISPLAY;
    }
}
