package com.follow.clash.core

import android.util.Log
import com.follow.clash.core.mobile.Mobile
import org.json.JSONObject
import java.io.File

/**
 * Which `libconcord.so` the process runs: one the in-app kernel update left under
 * `files/kernel`, else the APK's own.
 *
 * - `pending/` is a verified download waiting for a restart; it becomes `active/` here.
 * - `active/` is loaded unless `boot` shows two starts in a row that never settled, which
 *   reads as a kernel that crashes the app, or unless it fails to load or start. A start
 *   whose process last ended without a crash, as [lastExitCrashed] tells, did not fail.
 * - `loaded.json` tells the UI what runs, and why the download was set aside when it was.
 */
object KernelLoader {
    private const val TAG = "KernelLoader"
    private const val SETTLE_MILLIS = 15_000L
    private const val MAX_UNSETTLED = 2

    @Volatile
    var dir: File? = null

    // The APK's own library by its path: a downloaded one that opened but did not start
    // still answers to the bare name `libconcord.so`.
    @Volatile
    var bundled: String? = null

    // Null when the reason is unknown, before API 30.
    @Volatile
    var lastExitCrashed: (() -> Boolean?)? = null

    fun start() {
        val root = dir
        if (root == null) {
            Mobile.startCore(bundled)
            return
        }
        runCatching { root.mkdirs() }
        promote(root)
        val active = File(root, "active")
        val library = File(active, "libconcord.so")
        val boot = File(root, "boot")
        var fallback: String? = null
        var chosen: File? = library.takeIf { it.isFile }
        if (chosen != null) {
            if (runCatching { lastExitCrashed?.invoke() }.getOrNull() == false) boot.delete()
            if (readUnsettled(boot) >= MAX_UNSETTLED) {
                fallback = "crashed"
                chosen = null
            }
        }
        var code = 0
        if (chosen != null) {
            runCatching { boot.writeText((readUnsettled(boot) + 1).toString()) }
            code = Mobile.startCore(chosen.absolutePath)
            if (code != 0) {
                fallback = "load-$code"
                chosen = null
            }
        }
        if (chosen == null) {
            if (fallback != null) {
                Log.w(TAG, "Set the downloaded kernel aside: $fallback")
                active.deleteRecursively()
                boot.delete()
            }
            code = Mobile.startCore(bundled)
        }
        writeLoaded(root, chosen != null, active, fallback, code)
        if (chosen != null) settleLater(boot)
    }

    private fun readUnsettled(boot: File): Int = runCatching { boot.readText().trim().toInt() }.getOrDefault(0)

    private fun promote(root: File) {
        val pending = File(root, "pending")
        if (!File(pending, "libconcord.so").isFile) return
        val active = File(root, "active")
        active.deleteRecursively()
        if (pending.renameTo(active)) {
            File(root, "boot").delete()
        } else {
            Log.w(TAG, "Could not move the pending kernel into place")
        }
    }

    private fun writeLoaded(
        root: File,
        downloaded: Boolean,
        active: File,
        fallback: String?,
        code: Int,
    ) {
        val loaded = JSONObject()
        loaded.put("source", if (downloaded) "downloaded" else "bundled")
        loaded.put("code", code)
        if (fallback != null) loaded.put("fallback", fallback)
        if (downloaded) {
            runCatching { JSONObject(File(active, "kernel.json").readText()) }.getOrNull()?.let {
                loaded.put("kernel", it)
            }
        }
        runCatching { File(root, "loaded.json").writeText(loaded.toString()) }
    }

    private fun settleLater(boot: File) {
        Thread {
            Thread.sleep(SETTLE_MILLIS)
            boot.delete()
        }.apply {
            isDaemon = true
            name = "kernel-settle"
            start()
        }
    }
}
