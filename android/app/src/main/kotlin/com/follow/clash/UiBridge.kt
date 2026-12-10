package com.follow.clash

import android.app.PendingIntent
import android.content.Context
import android.content.pm.PackageInstaller
import android.graphics.Bitmap
import android.net.LocalServerSocket
import android.net.LocalSocket
import android.os.Build
import android.os.Process
import androidx.core.content.IntentCompat
import androidx.core.content.edit
import androidx.core.graphics.drawable.toBitmap
import com.follow.clash.common.GlobalState
import com.follow.clash.common.PendingCallback
import com.follow.clash.common.registerReceiverCompat
import com.follow.clash.common.shortcutId
import com.follow.clash.core.Core
import com.follow.clash.core.NativeCore
import com.follow.clash.models.SharedState
import com.follow.clash.packages.PackageResolver
import com.follow.clash.plugins.DefaultNetworkWatcher
import com.follow.clash.service.NetworkObserver
import com.follow.clash.service.models.VpnOptions
import com.google.gson.Gson
import com.google.gson.JsonArray
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume

/**
 * The local socket the Slint UI (libseasoncat_ui.so) talks to, so the Rust side makes no JNI
 * calls of its own. The socket lives in the abstract namespace as `<applicationId>.ui` and takes
 * only peers running as this app's uid.
 *
 * A frame is a u32 big-endian payload length, one channel byte and the payload. Channel 0 carries
 * the Core's JSON-RPC frames, forwarded to and from a Core session opened for the connection, as
 * FlClash's ServicePlugin forwards its UI's. Channel 1 carries shell commands and pushed state events.
 */
object UiBridge {
    private const val CH_CORE = 0
    private const val CH_SHELL = 1
    private const val MAX_FRAME = 64 shl 20
    private const val MAX_QUEUED = 4096
    private val GEO_ASSETS = listOf("GEOIP.metadb", "GEOSITE.dat")
    private const val BACKGROUND_CONSENT_TIMEOUT_MS = 60_000L
    private const val ROLE_UI = "ui"
    private const val ROLE_AGENT = "agent"

    // Which socket a connection came in on: `<pkg>.ui` is the Core's side (the VPN, the run
    // state, quick start prefs), `<pkg>.shell` the activity's (prompts, pickers, insets).
    // Once the Core runs in its own process each socket is served by its own process; in one
    // process both are served here.
    private const val KIND_CORE = 0
    private const val KIND_SHELL = 1

    /** This Core process's lifetime, so a UI recreated under the same Core runs no one-time work again. */
    val coreSession: String = java.util.UUID.randomUUID().toString()

    private val gson = Gson()
    private val packageResolver by lazy {
        PackageResolver(GlobalState.application.packageManager, GlobalState.application.packageName)
    }
    private val connections = CopyOnWriteArraySet<Connection>()

    @Volatile
    private var started = false

    @Volatile
    private var localNetworkAsked = false

    // AppPlugin.skipNotificationPermissionRequest: asked once per process, answered before starting.
    @Volatile
    private var notificationAsked = false

    @Volatile
    var activity: SlintActivity? = null

    private val pendingLinks = mutableListOf<String>()

    // A stop while a start still waits on the VPN consent drops that start, as
    // ServiceStateMachine.abandonVpnPreparation does for FlClash's own prompt.
    private val startTickets = AtomicLong()

    @Volatile
    private var waitingStart = 0L

    @Volatile
    private var abandonVpnPreparation: (() -> Unit)? = null

    /** A UI start still waits on its prompts; a toggle cancels it rather than starting. */
    val isStartWaiting: Boolean
        get() = waitingStart != 0L && waitingStart == startTickets.get()

    fun cancelPendingStart(): Boolean {
        val waiting = isStartWaiting
        val ticket = startTickets.incrementAndGet()
        abandonVpnPreparation?.invoke()
        // The consent dialog may be up in the UI's process: the UI drops it (vpn.prepare.cancel).
        if (waiting) {
            broadcast(KIND_CORE, JsonObject().apply {
                addProperty("ev", "cancelStart")
                addProperty("ticket", ticket)
            })
        }
        return waiting
    }

    /** Held until a UI's hello takes them, as LinkPlugin's `takeLinks`, also when no UI is up. */
    fun link(url: String) {
        val message = JsonObject().apply {
            addProperty("ev", "link")
            addProperty("url", url)
        }
        synchronized(pendingLinks) {
            val delivered = connections.filter { it.greeted && it.kind == KIND_SHELL }.count { it.send(CH_SHELL, message) }
            if (delivered == 0) pendingLinks.add(url)
        }
    }

    /** A UI that can take a start: one still on its error page or connecting would drop it. */
    val hasReadyUi: Boolean
        get() = connections.any { it.greeted && it.ready }

    /** TilePlugin.handleStart: a UI that is up starts with its latest config and prompts. */
    fun requestStart() {
        broadcast(KIND_CORE, JsonObject().apply { addProperty("ev", "start") })
    }

    /** ServicePlugin.notifyStopped: a stop or a start given up, unless a newer request replaced it. */
    fun reportStopped(failure: String?) {
        if (ServiceState.isRunRequested) return
        broadcast(KIND_CORE, JsonObject().apply {
            addProperty("ev", "stopped")
            failure?.let { addProperty("failure", it) }
        })
    }

    private fun takeLinks(connection: Connection?): JsonArray = synchronized(pendingLinks) {
        connection?.greeted = true
        JsonArray().also { links ->
            pendingLinks.forEach(links::add)
            pendingLinks.clear()
        }
    }

    @Volatile
    private var coreStarted = false

    @Volatile
    private var shellStarted = false

    /**
     * The Core's side, in the process the VPN runs in: the Core, the agent, the network
     * observer and `<pkg>.ui`. Started by the application of that process, whatever started
     * it (the activity's binding, the tile, Always-on), so the socket is there for every entry.
     */
    @Synchronized
    fun startCore(context: Context) {
        if (coreStarted) return
        coreStarted = true
        // Off the main thread, as ServicePlugin loads it; a connection loads it again if first.
        // The GEO files come first, so a Core set up before any UI connects finds them.
        Thread({
            runCatching { extractGeoAssets() }.onFailure { GlobalState.log("Unable to unpack GEO files: $it") }
            loadCore()
            startAgent()
        }, "core-load").apply { isDaemon = true }.start()
        NetworkObserver.start()
        coreNetworkWatcher = watcher(context, KIND_CORE)
        val server = runCatching { LocalServerSocket("${context.packageName}.ui") }
            .onFailure { GlobalState.log("Unable to open the UI bridge: $it") }
            .getOrNull() ?: return
        Thread({ accept(server, KIND_CORE) }, "ui-bridge-accept").apply { isDaemon = true }.start()
        GlobalState.launch {
            ServiceState.runState.collect { state ->
                broadcast(KIND_CORE, JsonObject().apply {
                    addProperty("ev", "state")
                    addProperty("state", state.name)
                })
            }
        }
    }

    /** The activity's side, in the UI's process: `<pkg>.shell` and what only an activity can do. */
    @Synchronized
    fun startShell(context: Context) {
        if (shellStarted) return
        shellStarted = true
        context.applicationContext.registerReceiverCompat(
            installStatusReceiver,
            android.content.IntentFilter(installStatusAction()),
        )
        context.applicationContext.registerReceiverCompat(
            packageChangeReceiver,
            android.content.IntentFilter().apply {
                addAction(android.content.Intent.ACTION_PACKAGE_ADDED)
                addAction(android.content.Intent.ACTION_PACKAGE_REPLACED)
                addAction(android.content.Intent.ACTION_PACKAGE_FULLY_REMOVED)
                addDataScheme("package")
            },
        )
        networkWatcher = watcher(context, KIND_SHELL)
        val server = runCatching { LocalServerSocket("${context.packageName}.shell") }
            .onFailure { GlobalState.log("Unable to open the activity shell: $it") }
            .getOrNull() ?: return
        Thread({ accept(server, KIND_SHELL) }, "ui-shell-accept").apply { isDaemon = true }.start()
    }

    private fun watcher(context: Context, kind: Int) =
        context.getSystemService(android.net.ConnectivityManager::class.java)?.let { connectivity ->
            DefaultNetworkWatcher(connectivity) { state ->
                val wifi = state["wifi"] == true
                onWifi = wifi
                broadcast(kind, JsonObject().apply {
                    addProperty("ev", "network")
                    addProperty("wifi", wifi)
                    addProperty("vpn", state["vpn"] == true)
                })
            }
        }

    private var coreNetworkWatcher: DefaultNetworkWatcher? = null
    private var networkWatcher: DefaultNetworkWatcher? = null
    private var watching = false
    private var watchingNetwork = false
    private var watchingShellNetwork = false

    // BatteryPlugin.onListen: watched only while a UI is connected. AppPlugin's watchNetwork
    // also while the agent is, which parks and resumes on the Wi-Fi in use.
    @Synchronized
    private fun syncWatchers() {
        val wanted = connections.any { it.kind == KIND_SHELL }
        if (wanted != watching) {
            watching = wanted
            if (wanted) {
                OnDemandHost.watchOptimizations(::reportBattery)
            } else {
                OnDemandHost.unwatchOptimizations()
            }
        }
        // The UI's network events come from the shell's watcher, the agent's from the Core's.
        val shellNetwork = connections.any { it.kind == KIND_SHELL }
        if (shellNetwork != watchingShellNetwork) {
            watchingShellNetwork = shellNetwork
            if (shellNetwork) networkWatcher?.start() else networkWatcher?.stop()
        }
        val coreNetwork = connections.any { it.kind == KIND_CORE && it.role == ROLE_AGENT }
        if (coreNetwork != watchingNetwork) {
            watchingNetwork = coreNetwork
            if (coreNetwork) coreNetworkWatcher?.start() else coreNetworkWatcher?.stop()
        }
    }

    /** The paused notification's 停止, for the agent that keeps the park. */
    fun parkStopRequested() {
        broadcast(KIND_CORE, JsonObject().apply { addProperty("ev", "parkStop") })
    }

    private fun reportBattery(ignored: Boolean) {
        broadcast(KIND_SHELL, JsonObject().apply {
            addProperty("ev", "battery")
            addProperty("ignored", ignored)
        })
    }

    private fun loadCore() {
        runCatching { Core.load() }.onFailure { GlobalState.log("Unable to load the Core: $it") }
    }

    // The background agent (libseasoncat_agent.so) updates and applies with no window; it
    // connects back to this socket as role "agent".
    private fun startAgent() {
        runCatching { com.follow.clash.core.mobile.Mobile.startAgent(GlobalState.application.filesDir.path) }
            .onSuccess { code -> if (code != 0) GlobalState.log("The agent did not start: $code") }
            .onFailure { GlobalState.log("Unable to start the agent: $it") }
    }

    @Volatile
    private var onWifi = false

    /** Whether the activity is on screen, for a UI connection that missed the last resume. */
    @Volatile
    private var foreground = false

    /** The activity came back to the front: permissions may have changed in the settings. */
    fun resumed() {
        foreground = true
        broadcast(KIND_SHELL, JsonObject().apply {
            addProperty("ev", "resume")
            addProperty("fontScale", fontScale())
        })
    }

    /** The activity left the screen: the UI drops its page streams until the next resume. */
    fun paused() {
        foreground = false
        broadcast(KIND_SHELL, JsonObject().apply { addProperty("ev", "pause") })
    }

    fun trimMemory(level: Int) {
        broadcast(KIND_SHELL, JsonObject().apply {
            addProperty("ev", "trimMemory")
            addProperty("level", level)
        })
    }

    /** `Configuration.fontScale`, which text follows unless the theme sets its own scale. */
    private fun fontScale(): Float = GlobalState.application.resources.configuration.fontScale

    /** The names Tailscale's default host name is made from, the user's own first (FlClash `getDeviceNames`). */
    private fun deviceNames(): JsonArray =
        JsonArray().apply {
            listOfNotNull(
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N_MR1) {
                    android.provider.Settings.Global.getString(
                        GlobalState.application.contentResolver,
                        android.provider.Settings.Global.DEVICE_NAME,
                    )
                } else {
                    null
                },
                Build.MODEL,
            ).forEach { add(it) }
        }

    private fun accept(server: LocalServerSocket, kind: Int) {
        while (true) {
            val socket = try {
                server.accept()
            } catch (error: IOException) {
                GlobalState.log("UI bridge stopped accepting: $error")
                return
            }
            val uid = runCatching { socket.peerCredentials.uid }.getOrDefault(-1)
            if (uid != Process.myUid()) {
                GlobalState.log("UI bridge refused uid $uid")
                runCatching { socket.close() }
                continue
            }
            Connection(socket, kind).start()
        }
    }

    @Volatile
    private var edges: JsonObject? = null

    fun reportEdges(message: JsonObject) {
        if (message == edges) return
        edges = message
        broadcast(KIND_SHELL, message)
    }

    private fun broadcast(kind: Int, message: JsonObject) {
        connections.forEach { if (it.kind == kind) it.send(CH_SHELL, message) }
    }

    private class Connection(private val socket: LocalSocket, val kind: Int) {
        // A UI that stops reading is dropped, and reconnects, instead of growing this without end.
        private val output = LinkedBlockingQueue<Pair<Int, ByteArray>>(MAX_QUEUED)
        private var session = 0L

        @Volatile
        private var closed = false

        @Volatile
        var greeted = false

        // Set by `ui.ready` once the UI finished connecting to the Core.
        @Volatile
        var ready = false

        // From the hello: the window's UI, or the background agent, which takes no links,
        // starts or watchers.
        @Volatile
        var role = ROLE_UI

        // The start this UI began (vpn.begin), dropped if the UI goes before it starts.
        @Volatile
        var beganTicket = 0L

        fun start() {
            // Only the Core's socket opens a Core session; the shell's carries no Core frames.
            if (kind == KIND_CORE) {
                loadCore()
                session = NativeCore.open { frame ->
                    if (!closed) enqueue(CH_CORE, frame)
                    true
                }
            }
            connections.add(this)
            syncWatchers()
            Thread(::writeLoop, "ui-bridge-write").apply { isDaemon = true }.start()
            Thread(::readLoop, "ui-bridge-read").apply { isDaemon = true }.start()
        }

        fun send(channel: Int, message: JsonObject): Boolean {
            if (closed) return false
            return enqueue(channel, gson.toJson(message).toByteArray())
        }

        private fun enqueue(channel: Int, payload: ByteArray): Boolean {
            if (output.offer(channel to payload)) return true
            GlobalState.log("UI bridge: the UI fell $MAX_QUEUED frames behind")
            Thread(::close, "ui-bridge-close").apply { isDaemon = true }.start()
            return false
        }

        private fun writeLoop() {
            val out = DataOutputStream(socket.outputStream.buffered())
            try {
                while (!closed) {
                    val (channel, payload) = output.take()
                    if (channel < 0) break
                    out.writeInt(payload.size)
                    out.writeByte(channel)
                    out.write(payload)
                    if (output.isEmpty()) out.flush()
                }
            } catch (_: Exception) {
            } finally {
                close()
            }
        }

        private fun readLoop() {
            val input = DataInputStream(socket.inputStream.buffered())
            try {
                while (!closed) {
                    val length = input.readInt()
                    if (length < 0 || length > MAX_FRAME) break
                    val channel = input.readUnsignedByte()
                    val payload = ByteArray(length)
                    input.readFully(payload)
                    when (channel) {
                        CH_CORE -> if (session == 0L || !NativeCore.send(session, payload)) {
                            GlobalState.log("UI bridge: the Core refused a frame")
                        }
                        CH_SHELL -> handle(payload)
                    }
                }
            } catch (_: Exception) {
            } finally {
                close()
            }
        }

        fun close() {
            if (closed) return
            closed = true
            connections.remove(this)
            syncWatchers()
            // A UI gone in the middle of its start's prompts must not leave the tile's toggle
            // swallowed by a wait nobody ends.
            if (beganTicket != 0L && waitingStart == beganTicket) waitingStart = 0L
            output.clear()
            output.offer(-1 to ByteArray(0))
            val ended = session
            session = 0L
            if (ended != 0L) NativeCore.close(ended)
            runCatching { socket.close() }
        }

        private fun handle(payload: ByteArray) {
            val request = runCatching { JsonParser.parseString(String(payload)).asJsonObject }.getOrNull() ?: return
            val id = request.get("id")
            GlobalState.launch {
                val answer = runCatching { command(request, this@Connection) }.getOrElse { error ->
                    JsonObject().apply {
                        addProperty("ok", false)
                        addProperty("error", error.message ?: error.toString())
                    }
                }
                if (id != null) answer.add("id", id)
                send(CH_SHELL, answer)
            }
        }
    }

    private fun ok(block: JsonObject.() -> Unit = {}) = JsonObject().apply {
        addProperty("ok", true)
        block()
    }

    private suspend fun command(request: JsonObject, from: Connection?): JsonObject = when (request.get("op")?.asString) {
        "hello" -> if (request.get("role")?.asString == ROLE_AGENT) {
            from?.role = ROLE_AGENT
            syncWatchers()
            withContext(Dispatchers.IO) { extractGeoAssets() }
            ok {
                addProperty("home", GlobalState.application.filesDir.path)
                addProperty("sdkInt", Build.VERSION.SDK_INT)
                addProperty("state", ServiceState.runState.value.name)
                addProperty("wifi", onWifi)
                // How the Core's process ended last, for the agent's apply guard.
                GlobalState.lastExitInfo(GlobalState.coreProcessName)?.let { add("lastCoreExit", gson.toJsonTree(it)) }
            }
        } else if (from?.kind == KIND_CORE) {
            // The Core's half of the UI's hello; the activity's half comes on the shell socket.
            val lastCoreExit = withContext(Dispatchers.IO) {
                extractGeoAssets()
                GlobalState.lastExitInfo(GlobalState.coreProcessName)
            }
            from?.greeted = true
            ok {
                addProperty("home", GlobalState.application.filesDir.path)
                addProperty("sdkInt", Build.VERSION.SDK_INT)
                addProperty("state", ServiceState.runState.value.name)
                addProperty("coreSession", coreSession)
                lastCoreExit?.let { add("lastCoreExit", gson.toJsonTree(it)) }
            }
        } else {
            val lastExit = withContext(Dispatchers.IO) {
                GlobalState.lastExitInfo(GlobalState.application.packageName)
            }
            ok {
                addProperty("home", GlobalState.application.filesDir.path)
                addProperty("sdkInt", Build.VERSION.SDK_INT)
                addProperty("versionName", versionName())
                addProperty("wifi", onWifi)
                addProperty("foreground", foreground)
                edges?.let { add("insets", it) }
                systemSeeds()?.let { add("seeds", it) }
                addProperty("fontScale", fontScale())
                addProperty("isTelevision", isTelevision)
                add("deviceNames", deviceNames())
                add("links", takeLinks(from))
                lastExit?.let { add("lastExit", gson.toJsonTree(it)) }
            }
        }

        "shortcuts.init" -> {
            val labels = com.follow.clash.common.QuickAction.entries.associateWith { action ->
                request.get(action.shortcutId)?.asString ?: error("${action.shortcutId} missing")
            }
            initQuickShortcuts(labels)
            ok()
        }

        "ui.ready" -> {
            from?.ready = true
            ok()
        }

        "vpn.state" -> ok { addProperty("state", ServiceState.runState.value.name) }

        // The service's own start, so a UI that joins a running VPN counts from it.
        "vpn.runTime" -> {
            val startedAt = ServiceState.awaitRunTime()
            ok { addProperty("startedAt", startedAt) }
        }

        // A downloaded kernel loads only in a new process: the VPN stops first so its
        // notification and tunnel close cleanly, then RestartActivity opens the app again.
        "app.restart" -> {
            if (ServiceState.runState.value != RunState.STOPPED) {
                runCatching { ServiceState.requestStop().await() }
            }
            RestartActivity.restart(GlobalState.application)
            ok()
        }

        // A UI start in three steps, so the prompts can run in the UI's process while the
        // tickets stay with the service: begin here, prepare on the shell, start here.
        "vpn.begin" -> {
            val ticket = startTickets.incrementAndGet()
            waitingStart = ticket
            from?.beganTicket = ticket
            ok { addProperty("ticket", ticket) }
        }

        "vpn.prepare" -> {
            val options = gson.fromJson(request.get("vpnOptions"), VpnOptions::class.java)
                ?: error("vpnOptions missing")
            val granted = awaitStartPrompts(options)
            ok { addProperty("granted", granted) }
        }

        // The tile toggled while the consent dialog was up (ev:cancelStart).
        "vpn.prepare.cancel" -> {
            abandonVpnPreparation?.invoke()
            ok()
        }

        "vpn.start" -> {
            val options = gson.fromJson(request.get("vpnOptions"), VpnOptions::class.java)
                ?: error("vpnOptions missing")
            val begun = request.get("ticket")?.asLong
            val ticket = begun ?: startTickets.incrementAndGet()
            if (begun == null) waitingStart = ticket
            val permitted = try {
                if (begun == null) awaitStartPrompts(options) else request.get("granted")?.asBoolean == true
            } finally {
                if (waitingStart == ticket) waitingStart = 0L
                if (from?.beganTicket == ticket) from?.beganTicket = 0L
            }
            if (ticket != startTickets.get()) {
                ok {
                    addProperty("state", ServiceState.runState.value.name)
                    addProperty("cancelled", true)
                }
            } else {
                if (!permitted) error("需要VPN权限")
                val state = sharedState(request, options)
                ServiceState.syncSharedState(state)
                // The first apply runs beside this start; its vpn.sync saves the setup params.
                if (state.setupParams != null) persistForQuickStart(state)
                ServiceState.requestStart()
                ok { addProperty("state", ServiceState.runState.value.name) }
            }
        }

        // FlClash's syncState: retitles the running notification without starting anything.
        "vpn.sync" -> {
            val options = gson.fromJson(request.get("vpnOptions"), VpnOptions::class.java)
                ?: error("vpnOptions missing")
            val state = sharedState(request, options)
            ServiceState.syncSharedState(state)
            persistForQuickStart(state)
            ok { addProperty("state", ServiceState.runState.value.name) }
        }

        "vpn.stop" -> {
            ServiceState.requestStop().await()
            ok { addProperty("state", ServiceState.runState.value.name) }
        }

        // The agent parks a run on an excluded Wi-Fi: the paused notification goes up first,
        // while the VPN's own still holds the process in the foreground, then the VPN stops.
        "park.enter" -> {
            ParkService.show(GlobalState.application)
            if (request.get("stop")?.asBoolean == true) {
                ServiceState.requestStop().await()
            }
            ok { addProperty("state", ServiceState.runState.value.name) }
        }

        // Leaving it: the run starts again from the quick start state the agent keeps, and
        // only then the paused notification goes, so the process is never left unheld.
        "park.leave" -> {
            if (request.get("resume")?.asBoolean == true) {
                runCatching { ServiceState.resumeFromPark() }
                    .onFailure { GlobalState.log("Unable to resume the parked run: $it") }
            }
            ParkService.hide(GlobalState.application)
            ok { addProperty("state", ServiceState.runState.value.name) }
        }

        // The memory card's figures for this process (the Core's, when it runs in `:core`): the
        // raw /proc files, read when the UI asks while the card shows; the UI parses them.
        "proc.memory" -> withContext(Dispatchers.IO) {
            val read = { name: String -> runCatching { File("/proc/self/$name").readText() }.getOrDefault("") }
            ok {
                addProperty("pid", Process.myPid())
                addProperty("status", read("status"))
                addProperty("rollup", read("smaps_rollup"))
            }
        }

        "clipboard.set" -> {
            val text = request.get("text")?.asString ?: ""
            withContext(Dispatchers.Main) {
                val clipboard = GlobalState.application
                    .getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                clipboard.setPrimaryClip(android.content.ClipData.newPlainText("SeasonCat", text))
            }
            ok()
        }

        "clipboard.get" -> {
            val text = withContext(Dispatchers.Main) {
                val app = GlobalState.application
                val clipboard = app.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(app)?.toString() ?: ""
            }
            ok { addProperty("text", text) }
        }

        // AppPlugin's getPackages and isInstalledAppsPermissionGranted, for the access control page.
        "packages.list" -> {
            val (packages, granted) = withContext(Dispatchers.IO) {
                packageResolver.installedPackages to packageResolver.hasInstalledAppsPermission()
            }
            ok {
                add("packages", gson.toJsonTree(packages))
                addProperty("granted", granted)
            }
        }

        // getPackageIcon, as PNG files the Rust side can decode: each name's file, or "" when
        // the package has no icon to give.
        "packages.icons" -> {
            val names = request.getAsJsonArray("names")?.map { it.asString } ?: emptyList()
            val paths = withContext(Dispatchers.IO) { names.associateWith { pngIconPath(it) } }
            ok { add("paths", gson.toJsonTree(paths)) }
        }

        // getChinaPackageNames: the installed apps `intelligentSelected` keeps out of the VPN.
        "packages.china" -> {
            val names = withContext(Dispatchers.IO) { packageResolver.getChinaPackageNames() }
            ok { add("packages", gson.toJsonTree(names)) }
        }

        // requestInstalledAppsPermission.
        "packages.request" -> {
            val granted = packageResolver.hasInstalledAppsPermission() || run {
                val host = activity ?: error("界面未就绪")
                withContext(Dispatchers.Main) {
                    suspendCancellableCoroutine { continuation ->
                        host.requestPermission(PackageResolver.GET_INSTALLED_APPS) { granted ->
                            if (continuation.isActive) continuation.resume(granted)
                        }
                    }
                }
            }
            if (granted) packageResolver.invalidate()
            ok { addProperty("granted", granted) }
        }

        // openAppSettings: this app's page in the system settings.
        "app.settings" -> {
            val app = GlobalState.application
            val intent = android.content.Intent(
                android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                android.net.Uri.fromParts("package", app.packageName, null),
            ).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
            withContext(Dispatchers.Main) { app.startActivity(intent) }
            ok()
        }

        // The picked document is copied to `dest` (a path inside the app's files), as
        // FlClash's picker.pickerFile reads its bytes.
        "file.open" -> {
            val dest = File(request.get("dest")?.asString ?: error("dest missing"))
            val intent = android.content.Intent(android.content.Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(android.content.Intent.CATEGORY_OPENABLE)
                .setType("*/*")
            val uri = documentFor(intent)
            if (uri == null) {
                ok { addProperty("cancelled", true) }
            } else {
                val resolver = GlobalState.application.contentResolver
                val name = withContext(Dispatchers.IO) {
                    dest.parentFile?.mkdirs()
                    resolver.openInputStream(uri)?.use { input ->
                        dest.outputStream().use { output -> input.copyTo(output, 1 shl 16) }
                    } ?: error("无法读取文件")
                    resolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)
                        ?.use { cursor -> if (cursor.moveToFirst()) cursor.getString(0) else null }
                }
                ok { addProperty("name", name ?: "") }
            }
        }

        // picker.saveFile: the user picks where `src` is written, under `name`.
        "file.save" -> {
            val src = File(request.get("src")?.asString ?: error("src missing"))
            val intent = android.content.Intent(android.content.Intent.ACTION_CREATE_DOCUMENT)
                .addCategory(android.content.Intent.CATEGORY_OPENABLE)
                .setType("application/octet-stream")
                .putExtra(android.content.Intent.EXTRA_TITLE, request.get("name")?.asString ?: src.name)
            val uri = documentFor(intent)
            if (uri == null) {
                ok { addProperty("cancelled", true) }
            } else {
                withContext(Dispatchers.IO) {
                    GlobalState.application.contentResolver.openOutputStream(uri, "wt")?.use { output ->
                        src.inputStream().use { input -> input.copyTo(output, 1 shl 16) }
                    } ?: error("无法写入文件")
                }
                ok()
            }
        }

        // With a camera: QrScanActivity's codes (`invalid` reopens its hint), else a picked
        // image written to `dest` as one luma byte per pixel for the Rust decoder.
        "qr.capture" -> if (request.get("source")?.asString != "image" && hasCamera()) {
            val host = activity ?: error("界面未就绪")
            val invalid = request.get("invalid")?.takeIf { it.isJsonPrimitive }?.asString
            val colors = scanColors(request.get("colors")?.takeIf { it.isJsonObject }?.asJsonObject)
            val outcome = withContext(Dispatchers.Main) {
                suspendCancellableCoroutine { continuation ->
                    QrScanner.request(host, invalid, colors) { o -> if (continuation.isActive) continuation.resume(o) }
                }
            }
            when (outcome) {
                is QrScanner.Outcome.Codes -> ok {
                    add("codes", JsonArray().apply { outcome.values.forEach { add(it) } })
                    addProperty("album", outcome.album)
                }
                QrScanner.Outcome.Closed -> ok { addProperty("cancelled", true) }
            }
        } else {
            val dest = File(request.get("dest")?.asString ?: error("dest missing"))
            val uri = documentFor(
                android.content.Intent(android.content.Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(android.content.Intent.CATEGORY_OPENABLE)
                    .setType("image/*"),
            )
            if (uri == null) {
                ok { addProperty("cancelled", true) }
            } else {
                val size = withContext(Dispatchers.IO) { QrImage.writeLuma(uri, dest) } ?: error("无法读取图片")
                ok {
                    addProperty("width", size.first)
                    addProperty("height", size.second)
                }
            }
        }

        "qr.close" -> {
            withContext(Dispatchers.Main) { QrScanner.close() }
            ok()
        }

        // AppPlugin.requestLocalNetworkPermission, before the TV serves its send page.
        "lan.permission" -> {
            val app = GlobalState.application
            val granted = Build.VERSION.SDK_INT < Build.VERSION_CODES.CINNAMON_BUN ||
                app.checkSelfPermission(android.Manifest.permission.ACCESS_LOCAL_NETWORK) ==
                android.content.pm.PackageManager.PERMISSION_GRANTED ||
                requestPermission(android.Manifest.permission.ACCESS_LOCAL_NETWORK)
            ok { addProperty("granted", granted) }
        }

        "url.open" -> {
            val url = request.get("url")?.asString ?: error("url missing")
            val intent = android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url))
                .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
            withContext(Dispatchers.Main) { GlobalState.application.startActivity(intent) }
            ok()
        }

        // `handleClose`: minimizeOnExit sends the task back, else the activity ends.
        "app.close" -> {
            val minimize = request.get("minimize")?.asBoolean ?: true
            withContext(Dispatchers.Main) {
                val host = activity
                if (host != null) {
                    if (minimize) {
                        host.moveTaskToBack(true)
                    } else {
                        host.finish()
                    }
                }
            }
            ok()
        }

        // `clearPreferences` in `clearAppData`: the tile's quick start goes with the data.
        "app.clearPreferences" -> {
            GlobalState.application
                .getSharedPreferences(QUICK_START_PREFERENCES, Context.MODE_PRIVATE)
                .edit(commit = true) { clear() }
            ok()
        }

        // `hidden` in the general settings: the task leaves the recent apps.
        "app.hidden" -> {
            val hidden = request.get("value")?.asBoolean ?: false
            withContext(Dispatchers.Main) {
                val taskId = activity?.taskId ?: error("界面未就绪")
                val manager = GlobalState.application
                    .getSystemService(Context.ACTIVITY_SERVICE) as android.app.ActivityManager
                val current = manager.appTasks.firstOrNull { task ->
                    @Suppress("DEPRECATION")
                    val id = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) task.taskInfo?.taskId else task.taskInfo?.id
                    id == taskId
                } ?: error("未找到当前任务")
                current.setExcludeFromRecents(hidden)
            }
            ok()
        }

        "window.bars" -> {
            val dark = request.get("dark")?.asBoolean ?: false
            withContext(Dispatchers.Main) { activity?.barsDark(dark) }
            ok()
        }

        // WifiSsidPlugin and BatteryPlugin, for the on-demand page.
        "wifi.ssid" -> {
            val ssid = OnDemandHost.ssid()
            ok { addProperty("ssid", ssid) }
        }

        "wifi.permission" -> {
            val permission = OnDemandHost.checkPermission()
            ok { addProperty("permission", permission) }
        }

        "wifi.request" -> {
            val host = activity ?: error("界面未就绪")
            val permission = OnDemandHost.requestPermission(host)
            ok { addProperty("permission", permission) }
        }

        "battery.ignored" -> ok { addProperty("ignored", OnDemandHost.ignoringOptimizations()) }

        "battery.request" -> {
            val host = activity ?: error("界面未就绪")
            val ignored = OnDemandHost.requestIgnoreOptimizations(host)
            ok { addProperty("ignored", ignored) }
        }

        // AppPlugin's CA methods for the MITM page; `der` is the certificate in base64.
        "ca.locate" -> {
            val found = withContext(Dispatchers.IO) { SystemCaStore.locate(der(request)) }
            ok { found.forEach { (key, value) -> addProperty(key, value) } }
        }

        "ca.installRoot" -> {
            val outcome = withContext(Dispatchers.IO) { SystemCaStore.install(GlobalState.application, der(request)) }
            ok { addProperty("outcome", outcome) }
        }

        "ca.removeRoot" -> {
            val removed = withContext(Dispatchers.IO) { SystemCaStore.remove(GlobalState.application, der(request)) }
            ok { addProperty("removed", removed) }
        }

        "ca.rootAccess" -> ok { addProperty("granted", SystemCaStore.hasRootAccess(GlobalState.application)) }

        "ca.install" -> {
            val outcome = installCaCertificate(
                der(request),
                request.get("name")?.asString ?: error("name missing"),
                request.get("fileName")?.asString ?: error("fileName missing"),
            )
            ok { addProperty("outcome", outcome) }
        }

        "ca.settings" -> {
            val user = request.get("userCredentials")?.asBoolean ?: false
            val opened = withContext(Dispatchers.Main) { openCertificateSettings(user) }
            ok { addProperty("opened", opened) }
        }

        // AppPlugin.installPackage: the PackageInstaller status, once the session ends.
        "update.install" -> {
            val apk = File(request.get("path")?.asString ?: error("path missing"))
            val status = installPackage(apk)
            ok { addProperty("status", status) }
        }

        // Where the system download service kept updates before they downloaded in the app.
        "update.clear" -> {
            withContext(Dispatchers.IO) { updateDir()?.deleteRecursively() }
            ok()
        }

        else -> error("unknown op")
    }

    private fun updateDir(): File? =
        GlobalState.application.getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)
            ?.let { File(it, "update") }

    private val installCallback = PendingCallback<Int>()

    // AppPlugin.packageChangeReceiver: an app installed or removed, not one updating in place.
    private val packageChangeReceiver = object : android.content.BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: android.content.Intent?) {
            if (intent == null || intent.data?.schemeSpecificPart == GlobalState.application.packageName) return
            val addedByUpdate = intent.action == android.content.Intent.ACTION_PACKAGE_ADDED &&
                intent.getBooleanExtra(android.content.Intent.EXTRA_REPLACING, false)
            if (addedByUpdate) return
            packageResolver.invalidate()
            broadcast(KIND_SHELL, JsonObject().apply { addProperty("ev", "packages") })
        }
    }

    private val installStatusReceiver = object : android.content.BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: android.content.Intent?) {
            if (intent == null) return
            val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
            if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                confirmInstall(intent)
                return
            }
            if (status != PackageInstaller.STATUS_SUCCESS) {
                val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
                GlobalState.log("Package install ended with $status: $message")
            }
            installCallback.resolve(status)
        }
    }

    private fun installStatusAction() = "${GlobalState.application.packageName}.action.UI_INSTALL_STATUS"

    private suspend fun installPackage(apk: File): Int = suspendCancellableCoroutine { continuation ->
        val callback: (Int) -> Unit = { status -> if (continuation.isActive) continuation.resume(status) }
        installCallback.replace(callback, supersededValue = PackageInstaller.STATUS_FAILURE_ABORTED)
        continuation.invokeOnCancellation { installCallback.cancel(callback) }
        GlobalState.launch(Dispatchers.IO) {
            try {
                commitInstallSession(apk)
            } catch (error: Exception) {
                GlobalState.log("Package install failed: $error")
                installCallback.resolve(PackageInstaller.STATUS_FAILURE)
            }
        }
    }

    private fun commitInstallSession(apk: File) {
        val application = GlobalState.application
        val installer = application.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
            .apply { setAppPackageName(application.packageName) }
        val sessionId = installer.createSession(params)
        try {
            installer.openSession(sessionId).use { session ->
                apk.inputStream().use { input ->
                    session.openWrite(apk.name, 0, apk.length()).use { output ->
                        input.copyTo(output, 1 shl 16)
                        session.fsync(output)
                    }
                }
                session.commit(installStatusIntent(sessionId).intentSender)
            }
        } catch (error: Exception) {
            runCatching { installer.abandonSession(sessionId) }
            throw error
        }
    }

    // The installer writes the status into the intent's extras.
    private fun installStatusIntent(sessionId: Int): PendingIntent {
        val application = GlobalState.application
        val intent = android.content.Intent(installStatusAction()).setPackage(application.packageName)
        val mutable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        return PendingIntent.getBroadcast(
            application,
            sessionId,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or mutable,
        )
    }

    private fun confirmInstall(intent: android.content.Intent) = GlobalState.launch(Dispatchers.Main) {
        val confirmation = IntentCompat.getParcelableExtra(
            intent,
            android.content.Intent.EXTRA_INTENT,
            android.content.Intent::class.java,
        )
        if (confirmation == null) {
            installCallback.resolve(PackageInstaller.STATUS_FAILURE)
            return@launch
        }
        val host = activity
        if (host != null) {
            host.startActivity(confirmation)
        } else {
            GlobalState.application.startActivity(confirmation.addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
        }
    }

    private fun der(request: JsonObject): ByteArray =
        android.util.Base64.decode(request.get("der")?.asString ?: error("der missing"), android.util.Base64.DEFAULT)

    // From Android 11 an app can no longer hand a CA certificate to the
    // installer; the user picks the saved file under Settings instead.
    private suspend fun installCaCertificate(der: ByteArray, name: String, fileName: String): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            val intent = android.security.KeyChain.createInstallIntent().apply {
                putExtra(android.security.KeyChain.EXTRA_CERTIFICATE, der)
                putExtra(android.security.KeyChain.EXTRA_NAME, name)
            }
            return if (withContext(Dispatchers.Main) { startSettings(intent) }) "prompted" else "unavailable"
        }
        withContext(Dispatchers.IO) { saveToDownloads(der, fileName) }
        return "saved"
    }

    @androidx.annotation.RequiresApi(Build.VERSION_CODES.Q)
    private fun saveToDownloads(data: ByteArray, fileName: String) {
        val resolver = GlobalState.application.contentResolver
        val collection = android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI
        val existing = resolver.query(
            collection,
            arrayOf(android.provider.MediaStore.MediaColumns._ID),
            "${android.provider.MediaStore.MediaColumns.DISPLAY_NAME} = ?",
            arrayOf(fileName),
            null,
        )?.use { cursor ->
            if (cursor.moveToFirst()) android.content.ContentUris.withAppendedId(collection, cursor.getLong(0)) else null
        }
        val uri = existing ?: resolver.insert(
            collection,
            android.content.ContentValues().apply {
                put(android.provider.MediaStore.MediaColumns.DISPLAY_NAME, fileName)
                put(android.provider.MediaStore.MediaColumns.MIME_TYPE, "application/x-x509-ca-cert")
            },
        ) ?: throw IOException("Unable to create $fileName in Downloads")
        resolver.openOutputStream(uri, "wt")?.use { it.write(data) }
            ?: throw IOException("Unable to write $fileName in Downloads")
    }

    // The list of user certificates is a Settings screen without a public
    // action on every ROM, so the security screen stands in for it.
    private fun openCertificateSettings(userCredentials: Boolean): Boolean {
        val intents = buildList {
            if (userCredentials) {
                add(android.content.Intent("com.android.settings.TRUSTED_CREDENTIALS_USER"))
            }
            add(android.content.Intent(android.provider.Settings.ACTION_SECURITY_SETTINGS))
            add(android.content.Intent(android.provider.Settings.ACTION_SETTINGS))
        }
        return intents.any(::startSettings)
    }

    private fun startSettings(intent: android.content.Intent): Boolean {
        val context: Context = activity ?: GlobalState.application.also {
            intent.addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return try {
            context.startActivity(intent)
            true
        } catch (_: android.content.ActivityNotFoundException) {
            false
        } catch (_: SecurityException) {
            false
        }
    }

    // DynamicColorPlugin's getCorePalette: the system palette's tones 40 and 80 seed the light
    // and dark schemes of a theme that follows the system.
    private fun systemSeeds(): JsonArray? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
        val resources = GlobalState.application.resources
        return JsonArray().apply {
            add(resources.getColor(android.R.color.system_accent1_600, null) and 0xFFFFFF)
            add(resources.getColor(android.R.color.system_accent1_200, null) and 0xFFFFFF)
        }
    }

    private fun pngIconPath(packageName: String): String = runCatching {
        val pm = GlobalState.application.packageManager
        val dir = File(GlobalState.application.cacheDir, "slint_icons").apply { mkdirs() }
        val updated = pm.getPackageInfo(packageName, 0).lastUpdateTime
        val file = File(dir, "$packageName-$updated.png")
        if (!file.exists()) {
            dir.listFiles { f -> f.name.startsWith("$packageName-") }?.forEach { it.delete() }
            val bitmap = pm.getApplicationIcon(packageName).toBitmap(96, 96, Bitmap.Config.ARGB_8888)
            val partial = File.createTempFile(file.name, ".tmp", dir)
            try {
                FileOutputStream(partial).use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
                partial.renameTo(file)
            } finally {
                partial.delete()
                bitmap.recycle()
            }
        }
        if (file.exists()) file.absolutePath else ""
    }.getOrDefault("")

    private fun versionName(): String = runCatching {
        val app = GlobalState.application
        @Suppress("DEPRECATION")
        app.packageManager.getPackageInfo(app.packageName, 0).versionName
    }.getOrNull() ?: ""

    private suspend fun documentFor(intent: android.content.Intent): android.net.Uri? {
        val host = activity ?: error("界面未就绪")
        return withContext(Dispatchers.Main) {
            suspendCancellableCoroutine { continuation ->
                host.startForResult(intent) { uri -> if (continuation.isActive) continuation.resume(uri) }
            }
        }
    }

    @Suppress("DEPRECATION")
    val isTelevision by lazy {
        val packageManager = GlobalState.application.packageManager
        packageManager.hasSystemFeature(android.content.pm.PackageManager.FEATURE_TELEVISION) ||
            packageManager.hasSystemFeature(android.content.pm.PackageManager.FEATURE_LEANBACK)
    }

    private fun hasCamera(): Boolean =
        GlobalState.application.packageManager.hasSystemFeature(android.content.pm.PackageManager.FEATURE_CAMERA_ANY)

    private fun scanColors(colors: JsonObject?): QrScanner.Colors? {
        colors ?: return null
        fun color(key: String): Int? = runCatching {
            android.graphics.Color.parseColor(colors.get(key).asString)
        }.getOrNull()
        return QrScanner.Colors(
            primary = color("primary") ?: return null,
            onPrimary = color("onPrimary") ?: return null,
            surface = color("surface") ?: return null,
            onSurface = color("onSurface") ?: return null,
            muted = color("muted") ?: return null,
            error = color("error") ?: return null,
        )
    }

    private suspend fun requestPermission(permission: String): Boolean {
        val host = activity ?: return false
        return withContext(Dispatchers.Main) {
            suspendCancellableCoroutine { continuation ->
                host.requestPermission(permission) { granted -> if (continuation.isActive) continuation.resume(granted) }
            }
        }
    }

    private suspend fun awaitStartPrompts(options: VpnOptions): Boolean {
        if (options.enable && !prepareVpn()) return false
        requestNotificationPermission()
        requestLocalNetworkPermission()
        return true
    }

    private suspend fun prepareVpn(): Boolean {
        val host = activity
        if (android.net.VpnService.prepare(GlobalState.application) == null) return true
        if (host == null) return false
        // A start from the tile or a shortcut while the UI is in the background: Android 10+ may
        // block the dialog, so the start gives up instead of waiting forever. The quick action
        // asks for the consent itself first, so this is only a fallback.
        val background = !foreground
        return withContext(Dispatchers.Main) {
            val prompt: suspend () -> Boolean = {
                suspendCancellableCoroutine { continuation ->
                    val answered = AtomicBoolean(false)
                    var abandon: (() -> Unit)? = null
                    // A late answer after a timeout must not clear a newer start's hook.
                    val release: () -> Unit = {
                        if (abandonVpnPreparation === abandon) abandonVpnPreparation = null
                    }
                    val answer: (Boolean) -> Unit = { granted ->
                        if (answered.compareAndSet(false, true)) {
                            release()
                            continuation.resume(granted)
                        }
                    }
                    abandon = { answer(false) }
                    abandonVpnPreparation = abandon
                    continuation.invokeOnCancellation {
                        answered.set(true)
                        release()
                    }
                    host.prepareVpn(answer)
                }
            }
            if (background) {
                withTimeoutOrNull(BACKGROUND_CONSENT_TIMEOUT_MS) { prompt() } ?: false
            } else {
                prompt()
            }
        }
    }

    private fun sharedState(request: JsonObject, options: VpnOptions) = SharedState(
        currentProfileName = request.get("profileName")?.asString ?: "SeasonCat",
        stopText = request.get("stopText")?.asString ?: SharedState().stopText,
        startTip = request.get("startTip")?.asString ?: SharedState().startTip,
        stopTip = request.get("stopTip")?.asString ?: SharedState().stopTip,
        vpnOptions = options,
        setupParams = request.get("setupParams")?.takeIf { it.isJsonObject }?.asJsonObject,
        onlyStatisticsProxy = request.get("onlyStatisticsProxy")?.asBoolean ?: false,
        showStopAction = request.get("showStopAction")?.asBoolean ?: true,
        mitm = request.get("mitm")?.asBoolean ?: false,
    )

    // ServiceStateMachine.launchStart: asked once a process, and a refusal still starts.
    private suspend fun requestLocalNetworkPermission() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.CINNAMON_BUN || localNetworkAsked) return
        val permission = android.Manifest.permission.ACCESS_LOCAL_NETWORK
        val app = GlobalState.application
        if (app.checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED) return
        if (activity == null || !foreground) return
        localNetworkAsked = true
        requestPermission(permission)
    }

    private suspend fun requestNotificationPermission() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || notificationAsked) return
        val permission = android.Manifest.permission.POST_NOTIFICATIONS
        val app = GlobalState.application
        if (app.checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED) return
        if (activity == null || !foreground) return
        notificationAsked = true
        requestPermission(permission)
    }

    // The tile and quick actions start from these preferences when no UI is attached; the
    // setup params are the full config.apply arguments, profile path included.
    private fun persistForQuickStart(state: SharedState) {
        runCatching {
            GlobalState.application
                .getSharedPreferences(QUICK_START_PREFERENCES, Context.MODE_PRIVATE)
                .edit()
                .putString(QUICK_START_STATE_KEY, gson.toJson(state))
                .apply()
        }
    }

    // CoreController.initGeo: the Core reads these from its home; the APK carries them under
    // `assets/data` (app/build.gradle.kts). Once at a time: the Core's start, the agent's hello
    // and the UI's all ask for them as the Core's process comes up, and two copies written to
    // the same `.part` file at once would leave a broken one in place.
    private fun extractGeoAssets() = synchronized(GEO_ASSETS) {
        val home = GlobalState.application.filesDir
        GEO_ASSETS.forEach { name ->
            val target = File(home, name)
            if (target.exists()) return@forEach
            runCatching {
                val partial = File(home, "$name.part")
                GlobalState.application.assets.open("data/$name").use { input ->
                    partial.outputStream().use { output -> input.copyTo(output, 1 shl 16) }
                }
                check(partial.renameTo(target)) { "rename failed" }
            }.onFailure { GlobalState.log("Unable to extract $name: $it") }
        }
    }
}
