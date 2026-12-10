package com.follow.clash

import android.app.Application
import android.app.ApplicationExitInfo
import android.content.ComponentName
import android.content.Context
import android.os.Build
import com.follow.clash.common.GlobalState
import com.follow.clash.core.KernelLoader
import java.io.File

class FlClashApplication : Application() {
    override fun attachBaseContext(base: Context?) {
        super.attachBaseContext(base)
        GlobalState.init(this)
        val core = coreProcessName()
        GlobalState.coreProcessName = core
        GlobalState.isCoreProcess = currentProcessName() == core
        KernelLoader.dir = File(filesDir, "kernel")
        KernelLoader.bundled = base?.applicationInfo?.nativeLibraryDir?.let {
            File(it, "libconcord.so").takeIf { f -> f.isFile }?.absolutePath
        }
        // The kernel runs in the Core's process, so its crashes are that process's exits.
        KernelLoader.lastExitCrashed = {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                (GlobalState.lastExitInfo(GlobalState.coreProcessName)?.get("reason") as? Int)?.let {
                    it == ApplicationExitInfo.REASON_CRASH ||
                        it == ApplicationExitInfo.REASON_CRASH_NATIVE
                }
            } else {
                null
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        // Only the Core's process holds the service state and serves `<pkg>.ui`, whichever of
        // its components started it. The UI's, `:crash` and `:restart` stay out of it.
        if (!GlobalState.isCoreProcess) return
        // In a process of its own the Core's Java crashes are written apart from the UI's
        // crash.txt; the UI tells of them when it next connects (lastCoreExit, core-crash.txt).
        if (GlobalState.coreProcessName != packageName) {
            val previous = Thread.getDefaultUncaughtExceptionHandler()
            Thread.setDefaultUncaughtExceptionHandler { t, e ->
                runCatching {
                    File(filesDir, "core-crash.txt")
                        .writeText("java crash in ${t.name}:\n" + android.util.Log.getStackTraceString(e))
                }
                previous?.uncaughtException(t, e)
            }
        }
        // An active tile is bound only on request, so the first draw after a launch asks too.
        TileService.requestUpdate(this)
        UiBridge.startCore(this)
    }

    /** CoreHostService's declared process, which `-Psplit-process` sets. */
    private fun coreProcessName(): String =
        runCatching {
            packageManager.getServiceInfo(ComponentName(this, CoreHostService::class.java), 0).processName
        }.getOrNull() ?: packageName

    private fun currentProcessName(): String {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) return getProcessName()
        return runCatching {
            File("/proc/self/cmdline").readText().trimEnd('\u0000').substringBefore('\u0000')
        }.getOrDefault(packageName)
    }
}
