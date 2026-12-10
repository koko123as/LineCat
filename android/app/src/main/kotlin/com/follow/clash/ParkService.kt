package com.follow.clash

import android.app.Notification
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import com.follow.clash.common.Components
import com.follow.clash.common.GlobalState
import com.follow.clash.common.ensureNotificationChannel
import com.follow.clash.common.toPendingIntent

/**
 * Holds the Core's process in the foreground while the agent keeps a run parked on an excluded
 * Wi-Fi: the VPN service is stopped then, and without a foreground service of its own the
 * system could end the process, and the run would not come back when the Wi-Fi changes.
 * The agent decides when it shows (`park.enter` / `park.leave`); this only shows it.
 */
class ParkService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            // The notification's 停止: the agent lets the park go and calls park.leave.
            UiBridge.parkStopRequested()
            // Started by the button alone (no park shown in this process): nothing to hold.
            if (synchronized(lock) { !wanted && starting == 0 }) stopSelf(startId)
            return START_NOT_STICKY
        }
        // Owed for every start from show(), hide() or not: stopping first ends the process.
        try {
            ensureNotificationChannel()
            showForeground(notification())
        } catch (error: Exception) {
            GlobalState.log("Unable to show the paused notification: $error")
        }
        val stop = synchronized(lock) {
            if (starting > 0) starting--
            !wanted && starting == 0
        }
        // By this start's id: a show() that queued another start after the check keeps it.
        if (stop) stopSelf(startId)
        return START_NOT_STICKY
    }

    private fun notification(): Notification {
        val open = Intent().setComponent(Components.mainActivity).toPendingIntent
        val stop = Intent(this, ParkService::class.java).setAction(ACTION_STOP)
        val stopIntent = android.app.PendingIntent.getService(
            this,
            1,
            stop,
            android.app.PendingIntent.FLAG_IMMUTABLE or android.app.PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return NotificationCompat.Builder(this, GlobalState.NOTIFICATION_CHANNEL)
            .setSmallIcon(com.follow.clash.service.R.drawable.ic_service)
            .setContentTitle("已暂停：排除的 Wi-Fi")
            .setContentText("离开该 Wi-Fi 后自动恢复")
            .setContentIntent(open)
            .addAction(0, "停止", stopIntent)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .build()
    }

    private fun showForeground(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    @Suppress("DEPRECATION")
    override fun onDestroy() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        } else {
            stopForeground(true)
        }
        super.onDestroy()
    }

    companion object {
        // Beside the VPN's own notification (GlobalState.NOTIFICATION_ID), which it replaces.
        private const val NOTIFICATION_ID = 2
        private const val ACTION_STOP = "com.follow.clash.action.PARK_STOP"

        private val lock = Any()
        private var wanted = false
        private var starting = 0

        fun show(context: Context) {
            synchronized(lock) { showLocked(context) }
        }

        fun hide(context: Context) {
            synchronized(lock) { hideLocked(context) }
        }

        private fun showLocked(context: Context) {
            wanted = true
            val intent = Intent(context, ParkService::class.java)
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    context.startForegroundService(intent)
                } else {
                    context.startService(intent)
                }
                starting++
            } catch (error: Exception) {
                // ForegroundServiceStartNotAllowedException and its kin on Android 12+.
                GlobalState.log("Unable to start the paused notification: $error")
            }
        }

        private fun hideLocked(context: Context) {
            wanted = false
            if (starting > 0) return
            runCatching { context.stopService(Intent(context, ParkService::class.java)) }
                .onFailure { GlobalState.log("Unable to stop the paused notification: $it") }
        }
    }
}
