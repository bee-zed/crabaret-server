package com.crabaret.hub;

import android.app.*;
import android.content.*;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.*;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Keeps the modules running while the app is not on screen, and shows that in a notification. */
public class HubService extends Service {
    static final String STOP = "stop";
    static volatile boolean alive;
    private static final int NOTE = 1;
    private final ExecutorService work = Executors.newSingleThreadExecutor();
    private Hub hub;
    private PowerManager.WakeLock cpu;
    private WifiManager.WifiLock wifi;
    private WifiManager.MulticastLock calls;
    private boolean charging;
    private volatile int last;
    private volatile String danger = "";
    private final Handler clock = new Handler(Looper.getMainLooper());
    /** Every five minutes. It does not wake a sleeping phone. */
    private final Runnable look = new Runnable() {
        @Override public void run() {
            Intent i = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            if (i != null) {
                int level = i.getIntExtra(BatteryManager.EXTRA_LEVEL, 100) * 100 / Math.max(1, i.getIntExtra(BatteryManager.EXTRA_SCALE, 100)), heat = i.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0);
                hub.note(level, heat, charging);
                // Pausing and going on again lie apart, so that it does not switch back and forth
                boolean was = !danger.isEmpty();
                String now = heat >= (was ? 410 : 450) ? "Paused: the phone is too hot" : !charging && level <= (was ? 15 : 8) ? "Paused: the battery is nearly empty" : "";
                if (!now.equals(danger)) { danger = now; apply(); }
            }
            clock.postDelayed(this, 300_000);
        }
    };
    private final BroadcastReceiver power = new BroadcastReceiver() {
        @Override public void onReceive(Context c, Intent i) {
            boolean now = i.getAction().equals(Intent.ACTION_BATTERY_CHANGED) ? i.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0 : i.getAction().equals(Intent.ACTION_POWER_CONNECTED);
            if (now != charging) { charging = now; clock.removeCallbacks(look); look.run(); apply(); }
        }
    };

    static void wake(Context c) {
        Intent i = new Intent(c, HubService.class);
        if (Build.VERSION.SDK_INT >= 26) c.startForegroundService(i); else c.startService(i);
    }
    @Override public IBinder onBind(Intent i) { return null; }
    @Override public void onCreate() {
        hub = Hub.get(this);
        alive = true;
        Watch.on(this);
        Watch.fine(this);
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationChannel ch = new NotificationChannel("running", "Running servers", NotificationManager.IMPORTANCE_LOW);
            ch.setShowBadge(false);
            getSystemService(NotificationManager.class).createNotificationChannel(ch);
        }
        show();
        cpu = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "crabaret:server");
        cpu.setReferenceCounted(false);
        WifiManager w = (WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE);
        wifi = w.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "crabaret:server");
        wifi.setReferenceCounted(false);
        calls = w.createMulticastLock("crabaret:discovery");
        calls.setReferenceCounted(false);
        Intent now = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        charging = now != null && now.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0;
        // Only these two: a report on every change of level would wake the phone for nothing
        IntentFilter f = new IntentFilter(Intent.ACTION_POWER_CONNECTED);
        f.addAction(Intent.ACTION_POWER_DISCONNECTED);
        registerReceiver(power, f);
        hub.onChange = this::show;
        hub.onSettings = this::apply;
        hub.preparer = new Preparer(this, hub);
        hub.live = new Live(hub);
        look.run();
    }
    @Override public int onStartCommand(Intent i, int flags, int id) {
        last = id;
        show();
        if (i != null && STOP.equals(i.getAction())) for (Module m : hub.modules) m.want(false);
        apply();
        return START_STICKY;
    }
    /** Brings every module to the state the owner asked for. */
    private void apply() {
        work.execute(() -> {
            hub.held = hub.setting("onlyCharging") && !charging ? "Waiting for the charger" : hub.setting("protect") ? danger : "";
            boolean on = false, find = false;
            for (Module m : hub.modules) {
                if (m.wanted() && hub.held.isEmpty()) {
                    m.start();
                    on = true;
                    find |= m.settings().optBoolean(m.about.optString("discovery"));
                } else m.stop();
            }
            hold(cpu, on && (charging || hub.setting("keepAwake")));
            if (on && (charging || hub.setting("keepAwake"))) wifi.acquire(); else if (wifi.isHeld()) wifi.release();
            if (on && find) calls.acquire(); else if (calls.isHeld()) calls.release();
            show();
            hub.ring();
            // Not if another request has arrived in the meantime
            if (!hub.anyWanted() && stopSelfResult(last)) { Watch.off(this); stopForeground(true); }
        });
    }
    @SuppressWarnings("WakelockTimeout")
    private static void hold(PowerManager.WakeLock l, boolean on) { if (on) l.acquire(); else if (l.isHeld()) l.release(); }

    private void show() {
        String title = "Crabaret Server", text = hub.held;
        for (Module m : hub.modules) {
            if (!m.wanted() || !hub.held.isEmpty()) continue;
            String a = Hub.address();
            title = m.about.optString("name") + (m.running() ? " is running" : " is not running yet");
            text = m.running() ? (a.isEmpty() ? "No Wi-Fi address" : "http://" + a + ":" + m.port()) : m.describeProblem();
        }
        int fixed = Build.VERSION.SDK_INT >= 23 ? PendingIntent.FLAG_IMMUTABLE : 0;
        Notification.Builder b = Build.VERSION.SDK_INT >= 26 ? new Notification.Builder(this, "running") : new Notification.Builder(this);
        b.setSmallIcon(R.drawable.status).setContentTitle(title).setContentText(text).setOngoing(true).setShowWhen(false).setContentIntent(PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), fixed))
            .addAction(new Notification.Action.Builder(null, "Stop", PendingIntent.getService(this, 1, new Intent(this, HubService.class).setAction(STOP), fixed)).build());
        if (Build.VERSION.SDK_INT >= 31) b.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
        if (Build.VERSION.SDK_INT >= 34) startForeground(NOTE, b.build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE); else startForeground(NOTE, b.build());
    }
    @Override public void onDestroy() {
        alive = false;
        hub.onChange = null;
        hub.onSettings = null;
        if (hub.preparer != null) hub.preparer.end();
        hub.preparer = null;
        if (hub.live != null) hub.live.end();
        hub.live = null;
        clock.removeCallbacks(look);
        unregisterReceiver(power);
        hold(cpu, false);
        if (wifi.isHeld()) wifi.release();
        if (calls.isHeld()) calls.release();
        work.execute(() -> { for (Module m : hub.modules) if (!m.wanted()) m.stop(); });
        work.shutdown();
    }
}
