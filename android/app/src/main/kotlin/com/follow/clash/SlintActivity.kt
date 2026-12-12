package com.follow.clash

import android.app.NativeActivity
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.PixelFormat
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.view.HapticFeedbackConstants
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.view.WindowManager
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import androidx.core.view.WindowCompat

/**
 * The launcher activity: the Slint UI renders into this NativeActivity from
 * libseasoncat_ui.so (meta-data android.app.lib_name). This shell only does what the Rust
 * side must not: the VPN consent dialog and the permission prompts, plus the socket bridge
 * in [UiBridge].
 */
class SlintActivity : NativeActivity() {
    private var vpnCallback: ((Boolean) -> Unit)? = null
    private var documentCallback: ((android.net.Uri?) -> Unit)? = null
    private var permissionCallback: ((Boolean) -> Unit)? = null
    private val queuedPermissions = ArrayDeque<Pair<String, (Boolean) -> Unit>>()
    private var permissionsCallback: (() -> Unit)? = null
    private var settingsCallback: ((Boolean) -> Unit)? = null
    private val layoutListener = ViewTreeObserver.OnGlobalLayoutListener { reportEdges() }
    private var duplicate = false
    private var surfaceFormat = PixelFormat.RGBA_8888
    private var restartSurface = false
    private var surfaceView: SurfaceView? = null

    private var backCallback: Any? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        val crash = java.io.File(filesDir, "crash.txt")
        if (crash.exists()) {
            // Diagnostic: show why the last start failed (in its own process), so it can be reported without adb.
            val text = runCatching { crash.readText() }.getOrDefault("")
            crash.delete()
            val crashed = Intent(this, CrashActivity::class.java).putExtra("text", text)
            linkOf(intent)?.let { crashed.putExtra(CrashActivity.LINK, it) }
            startActivity(crashed)
            super.onCreate(savedInstanceState)
            finish()
            return
        }
        // singleTop opens a link from another app in that app's task, but NativeActivity runs one
        // Slint UI at a time (android_main waits its turn): this instance hands the link to the
        // UI that runs, brings it forward and finishes.
        val running = UiBridge.activity
        if (running != null && !running.isFinishing && !running.isDestroyed) {
            duplicate = true
            receiveLink(intent)
            super.onCreate(savedInstanceState)
            startActivity(
                Intent(this, SlintActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            )
            finish()
            return
        }
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { t, e ->
            runCatching { crash.writeText("java crash in ${t.name}:\n" + android.util.Log.getStackTraceString(e)) }
            previous?.uncaughtException(t, e)
        }
        // The bridge listens before the native thread starts and connects to it.
        UiBridge.start(applicationContext)
        UiBridge.activity = this
        SystemFont.export(applicationContext)
        super.onCreate(savedInstanceState)
        // Draw into a SurfaceView sized by layout, as GameActivity does, instead of the window
        // surface NativeActivity takes: in Flyme's small window that surface keeps the full
        // screen's size and is scaled down into the window, shrinking the whole phone layout.
        WindowCompat.setDecorFitsSystemWindows(window, false)
        // Android 15 makes the bars transparent by itself; before it the theme paints them.
        @Suppress("DEPRECATION")
        window.statusBarColor = Color.TRANSPARENT
        // Before Android 8 the navigation buttons stay white, so the bar keeps its colour.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            @Suppress("DEPRECATION")
            window.navigationBarColor = Color.TRANSPARENT
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        window.takeSurface(null)
        val surface = SurfaceView(this)
        surface.holder.addCallback(this)
        surfaceView = surface
        addContentView(surface, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        window.decorView.viewTreeObserver.addOnGlobalLayoutListener(layoutListener)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val callback = OnBackInvokedCallback { back() }
            onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_OVERLAY, callback)
            backCallback = callback
        }
        if (savedInstanceState == null) receiveLink(intent)
    }

    // Registered by libseasoncat_ui, which NativeActivity loads without System.loadLibrary.
    private external fun nativeBack(): Boolean

    private fun back() {
        if (runCatching { nativeBack() }.getOrDefault(false)) return
        moveTaskToBack(true)
    }

    @Suppress("OVERRIDE_DEPRECATION", "DEPRECATION")
    override fun onBackPressed() {
        if (duplicate) super.onBackPressed() else back()
    }

    /** Called by the UI over JNI when it waited for the previous UI and dropped this surface's InitWindow. */
    fun resurface() {
        runOnUiThread {
            val holder = surfaceView?.holder ?: return@runOnUiThread
            if (!holder.surface.isValid) return@runOnUiThread
            recreateSurface(holder)
            super.onWindowFocusChanged(hasWindowFocus())
        }
    }

    private fun recreateSurface(holder: SurfaceHolder) {
        restartSurface = false
        val frame = holder.surfaceFrame
        super.surfaceDestroyed(holder)
        super.surfaceCreated(holder)
        super.surfaceChanged(holder, surfaceFormat, frame.width(), frame.height())
    }

    /**
     * Flutter's `HapticFeedback.selectionClick`, which Android plays as a clock tick.
     *
     * Played on its own thread, never the main one: `performHapticFeedback` is a binder call
     * into the window manager (synchronous before Android 14 and on some vendor builds), and
     * this NativeActivity's touches reach the native queue through the main thread. Played
     * there, every tick of a drag across the dock held the touch stream for 100-400 ms. A tick
     * asked for while the last one is still out is dropped rather than queued.
     */
    fun haptic() {
        if (!hapticPending.compareAndSet(false, true)) return
        val view = window.decorView
        hapticHandler.post {
            runCatching { view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK) }
            hapticPending.set(false)
        }
    }

    /** `SystemUiOverlayStyle`'s icon brightness: dark icons over a light page. */
    fun barsDark(dark: Boolean) {
        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = !dark
            isAppearanceLightNavigationBars = !dark
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        receiveLink(intent)
    }

    // Recents relaunches an activity with the intent that first opened it.
    private fun receiveLink(intent: Intent?) {
        linkOf(intent)?.let(UiBridge::link)
    }

    private fun linkOf(intent: Intent?): String? {
        if (intent?.action != Intent.ACTION_VIEW ||
            intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        ) {
            return null
        }
        return intent.dataString
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        window.decorView.post { reportEdges() }
    }

    @Suppress("OVERRIDE_DEPRECATION", "DEPRECATION")
    override fun onMultiWindowModeChanged(isInMultiWindowMode: Boolean) {
        super.onMultiWindowModeChanged(isInMultiWindowMode)
        window.decorView.post { reportEdges() }
    }

    private fun reportEdges() {
        WindowEdges.of(window.decorView, UiBridge.isTelevision)?.let(UiBridge::reportEdges)
    }

    override fun onResume() {
        super.onResume()
        if (duplicate) return
        UiBridge.activity = this
        window.decorView.post { reportEdges() }
        UiBridge.resumed()
    }

    // onStop rather than onPause: the VPN consent and permission prompts pause the activity
    // while the UI stays on screen.
    override fun onStop() {
        super.onStop()
        restartSurface = true
        if (!duplicate) UiBridge.paused()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (!duplicate) UiBridge.trimMemory(level)
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        surfaceFormat = format
        super.surfaceChanged(holder, format, width, height)
    }

    // As FlutterSurfaceView does on surfaceCreated: back from the background, the renderer
    // starts over on the surface instead of trusting the one it held while stopped.
    override fun surfaceRedrawNeeded(holder: SurfaceHolder) {
        if (restartSurface && holder.surface.isValid) recreateSurface(holder)
        super.surfaceRedrawNeeded(holder)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) window.decorView.post { reportEdges() }
    }

    override fun onDestroy() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            (backCallback as? OnBackInvokedCallback)?.let(onBackInvokedDispatcher::unregisterOnBackInvokedCallback)
            backCallback = null
        }
        surfaceView = null
        if (UiBridge.activity === this) UiBridge.activity = null
        window.decorView.viewTreeObserver.let { if (it.isAlive) it.removeOnGlobalLayoutListener(layoutListener) }
        vpnCallback?.invoke(false)
        vpnCallback = null
        documentCallback?.invoke(null)
        documentCallback = null
        permissionCallback?.invoke(false)
        permissionCallback = null
        while (true) {
            val (_, queued) = queuedPermissions.removeFirstOrNull() ?: break
            queued(false)
        }
        permissionsCallback?.invoke()
        permissionsCallback = null
        settingsCallback?.invoke(false)
        settingsCallback = null
        super.onDestroy()
    }

    fun prepareVpn(callback: (Boolean) -> Unit) {
        val intent = VpnService.prepare(this)
        if (intent == null) {
            callback(true)
            return
        }
        vpnCallback?.invoke(false)
        vpnCallback = callback
        runCatching { startActivityForResult(intent, VPN_REQUEST) }
            .onFailure {
                vpnCallback = null
                callback(false)
            }
    }

    /** A document picker (open or create); [callback] gets the chosen uri, or null. */
    fun startForResult(intent: Intent, callback: (android.net.Uri?) -> Unit) {
        documentCallback?.invoke(null)
        documentCallback = callback
        runCatching { startActivityForResult(intent, DOCUMENT_REQUEST) }
            .onFailure {
                documentCallback = null
                callback(null)
            }
    }

    /** A runtime permission prompt; [callback] gets whether it was granted. */
    fun requestPermission(permission: String, callback: (Boolean) -> Unit) {
        // One prompt at a time: a second request waits for the first's answer instead of failing it.
        if (permissionCallback != null) {
            queuedPermissions.addLast(permission to callback)
            return
        }
        permissionCallback = callback
        runCatching { requestPermissions(arrayOf(permission), PERMISSION_REQUEST) }
            .onFailure {
                permissionCallback = null
                callback(false)
                nextPermission()
            }
    }

    private fun nextPermission() {
        val (permission, callback) = queuedPermissions.removeFirstOrNull() ?: return
        requestPermission(permission, callback)
    }

    /** Several runtime permissions in one prompt; [callback] runs once it is answered. */
    fun askPermissions(permissions: Array<String>, callback: () -> Unit) {
        permissionsCallback?.invoke()
        permissionsCallback = callback
        runCatching { requestPermissions(permissions, PERMISSIONS_REQUEST) }
            .onFailure {
                permissionsCallback = null
                callback()
            }
    }

    /** A settings page; [callback] gets true once the user is back from it, false when it did not open. */
    fun launchForResult(intent: Intent, callback: (Boolean) -> Unit) {
        settingsCallback?.invoke(false)
        settingsCallback = callback
        runCatching { startActivityForResult(intent, SETTINGS_REQUEST) }
            .onFailure {
                settingsCallback = null
                callback(false)
            }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == PERMISSIONS_REQUEST) {
            val callback = permissionsCallback
            permissionsCallback = null
            callback?.invoke()
            return
        }
        if (requestCode != PERMISSION_REQUEST) return
        val callback = permissionCallback
        permissionCallback = null
        callback?.invoke(grantResults.isNotEmpty() && grantResults.all { it == PackageManager.PERMISSION_GRANTED })
        nextPermission()
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == VPN_REQUEST) {
            val callback = vpnCallback
            vpnCallback = null
            callback?.invoke(resultCode == RESULT_OK)
            return
        }
        if (requestCode == SETTINGS_REQUEST) {
            val callback = settingsCallback
            settingsCallback = null
            callback?.invoke(true)
            return
        }
        if (requestCode == DOCUMENT_REQUEST) {
            val callback = documentCallback
            documentCallback = null
            callback?.invoke(if (resultCode == RESULT_OK) data?.data else null)
            return
        }
        super.onActivityResult(requestCode, resultCode, data)
    }

    private companion object {
        /** One thread for the haptic ticks, kept for the process. */
        val hapticHandler: android.os.Handler by lazy {
            val thread = android.os.HandlerThread("seasoncat-haptic")
            thread.start()
            android.os.Handler(thread.looper)
        }
        val hapticPending = java.util.concurrent.atomic.AtomicBoolean(false)
        const val VPN_REQUEST = 0x5643
        const val DOCUMENT_REQUEST = 0x4443
        const val PERMISSION_REQUEST = 0x5052
        const val PERMISSIONS_REQUEST = 0x5053
        const val SETTINGS_REQUEST = 0x5354
    }
}
