package com.crabaret.hub;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** Starts again, after the phone or the app restarts, what was running before. What the owner stopped stays stopped. */
public class BootReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context c, Intent i) {
        Hub h = Hub.get(c);
        boolean update = Intent.ACTION_MY_PACKAGE_REPLACED.equals(i.getAction());
        if (!update && !Intent.ACTION_BOOT_COMPLETED.equals(i.getAction())) return;
        if ((update || h.setting("startAtBoot")) && h.anyWanted()) HubService.wake(c);
    }
}
