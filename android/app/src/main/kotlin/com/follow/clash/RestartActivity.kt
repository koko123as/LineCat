package com.follow.clash

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Process
import com.follow.clash.common.GlobalState

/**
 * Restarts the Core's process so it loads another kernel: a process holds the first
 * `libconcord.so` it opened until it ends. This activity runs in its own process and ends the
 * one that asked. With the Core in `:core`, only that process goes: it is started again here
 * and the UI, still open behind this activity, reconnects to it. With everything in one process,
 * the app is opened again from the launcher as before.
 */
class RestartActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val pid = intent.getIntExtra(EXTRA_PID, -1)
        val coreOnly = intent.getBooleanExtra(EXTRA_CORE_ONLY, false)
        if (pid > 0) Process.killProcess(pid)
        if (coreOnly) {
            // A moment for the system to see the old process gone, so the start below makes a
            // new one rather than waiting on the dying record; started while this is in front.
            Handler(Looper.getMainLooper()).postDelayed({
                runCatching { startService(Intent(this, CoreHostService::class.java)) }
                    .onFailure { GlobalState.log("Unable to start the Core's process again: $it") }
                finish()
                Handler(Looper.getMainLooper()).postDelayed({ Runtime.getRuntime().exit(0) }, EXIT_DELAY_MS)
            }, RESTART_DELAY_MS)
            return
        }
        packageManager.getLaunchIntentForPackage(packageName)?.let { launch ->
            startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
        }
        finish()
        Runtime.getRuntime().exit(0)
    }

    companion object {
        private const val EXTRA_PID = "pid"
        private const val EXTRA_CORE_ONLY = "coreOnly"
        private const val RESTART_DELAY_MS = 300L
        private const val EXIT_DELAY_MS = 500L

        /** Called in the Core's process (`app.restart`), whose pid goes with the intent. */
        fun restart(context: Context) {
            val coreOnly = GlobalState.coreProcessName != context.packageName
            val intent =
                Intent(context, RestartActivity::class.java)
                    .putExtra(EXTRA_PID, Process.myPid())
                    .putExtra(EXTRA_CORE_ONLY, coreOnly)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(intent)
        }
    }
}
