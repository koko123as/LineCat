package com.follow.clash

import android.app.Application
import android.content.Context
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
    }
}
