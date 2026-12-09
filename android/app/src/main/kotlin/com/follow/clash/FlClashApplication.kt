package com.follow.clash

import android.app.Application
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import com.follow.clash.common.GlobalState
import com.follow.clash.core.KernelLoader
import java.io.File

class FlClashApplication : Application() {
    override fun attachBaseContext(base: Context?) {
        super.attachBaseContext(base)
        GlobalState.init(this)
        KernelLoader.dir = File(filesDir, "kernel")
        KernelLoader.bundled = base?.applicationInfo?.nativeLibraryDir?.let {
            File(it, "libconcord.so").takeIf { f -> f.isFile }?.absolutePath
        }
        KernelLoader.lastExitCrashed = {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                (GlobalState.lastExitInfo()?.get("reason") as? Int)?.let {
                    it == ApplicationExitInfo.REASON_CRASH ||
                        it == ApplicationExitInfo.REASON_CRASH_NATIVE
                }
            } else {
                null
            }
        }
    }

    // An active tile is bound only on request, so the first draw after a launch asks too.
    override fun onCreate() {
        super.onCreate()
        TileService.requestUpdate(this)
    }
}
