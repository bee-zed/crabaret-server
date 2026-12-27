package com.crabaret.hub;

import android.content.*;

/** Android's installer tells here how it went */
public class UpdateReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context c, Intent i) { Updater.get(c).answered(c, i); }
}
