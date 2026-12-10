package com.follow.clash

import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.IBinder

/**
 * The Core's process entry: the activity binds it, so `:core` starts with the UI and comes back
 * while bound if it dies. The application of that process already started the Core's side
 * (UiBridge.startCore); starting it again here is a no-op kept for clarity.
 */
class CoreHostService : Service() {
    private val binder = Binder()

    override fun onCreate() {
        super.onCreate()
        UiBridge.startCore(applicationContext)
    }

    // A start (RestartActivity after a kernel switch) only brings the process back; the UI's
    // binding is what keeps it, so the start does not linger as a started service.
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        stopSelf(startId)
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder = binder
}
