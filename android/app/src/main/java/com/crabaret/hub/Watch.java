package com.crabaret.hub;

import android.app.*;
import android.app.job.*;
import android.content.*;
import android.os.Build;

/**
 * Android ends this app when it updates WebView, which the app's screens use, and does not start the server again.
 * So Android is asked to call here now and then. What the owner stopped stays stopped, and after a restart of the phone BootReceiver decides.
 */
public class Watch extends JobService {
    private static final int JOB = 1, NOTE = 2;

    static void on(Context c) {
        JobScheduler s = c.getSystemService(JobScheduler.class);
        for (JobInfo j : s.getAllPendingJobs()) if (j.getId() == JOB) return;
        // Fifteen minutes is the shortest that Android allows
        s.schedule(new JobInfo.Builder(JOB, new ComponentName(c, Watch.class)).setPeriodic(900_000).build());
    }
    static void off(Context c) { c.getSystemService(JobScheduler.class).cancel(JOB); }
    static void fine(Context c) { c.getSystemService(NotificationManager.class).cancel(NOTE); }

    @Override public boolean onStartJob(JobParameters p) {
        if (!Hub.get(this).anyWanted()) off(this);
        else if (!HubService.alive) try { HubService.wake(this); } catch (IllegalStateException | SecurityException e) { tell(); }
        return false;
    }
    @Override public boolean onStopJob(JobParameters p) { return false; }

    /** Android 12 and newer allow a start from here only if the owner has turned battery saving off for this app */
    private void tell() {
        NotificationManager m = getSystemService(NotificationManager.class);
        if (Build.VERSION.SDK_INT >= 26) m.createNotificationChannel(new NotificationChannel("stopped", "Server stopped", NotificationManager.IMPORTANCE_DEFAULT));
        Notification.Builder b = Build.VERSION.SDK_INT >= 26 ? new Notification.Builder(this, "stopped") : new Notification.Builder(this);
        m.notify(NOTE, b.setSmallIcon(R.drawable.status).setContentTitle("The server was stopped by Android").setContentText("Touch to start it again.").setAutoCancel(true).setOnlyAlertOnce(true)
            .setContentIntent(PendingIntent.getActivity(this, 2, new Intent(this, MainActivity.class), Build.VERSION.SDK_INT >= 23 ? PendingIntent.FLAG_IMMUTABLE : 0)).build());
    }
}
