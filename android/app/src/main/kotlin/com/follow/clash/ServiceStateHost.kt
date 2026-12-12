package com.follow.clash

import android.net.VpnService
import com.follow.clash.common.GlobalState
import com.follow.clash.models.SharedState
import com.follow.clash.service.ServiceConfig
import com.follow.clash.service.models.NotificationParams
import kotlinx.coroutines.CoroutineScope
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The machine owns the arbitration and the transitions; this is only the part that cannot run on a
 * plain JVM, so unit tests can drive the state machine with an in-memory implementation.
 */
internal interface ServiceStateHost {
    val scope: CoroutineScope
    val runner: ServiceRunner
    val homeDirPath: String
    val sdkInt: Int

    fun log(message: String)

    fun showToast(message: String)

    fun updateNotificationParams(params: NotificationParams)

    fun updateMitm(enabled: Boolean)

    fun loadSharedState(): SharedState

    fun isVpnPermissionGranted(): Boolean

    fun tile(): TileGateway?

    fun app(): AppGateway?

    fun notifyStopped(failure: StartFailure?, stillCurrent: () -> Boolean)

    suspend fun quickSetup(initParams: String, setupParams: String): Result<String>
}

internal fun interface TileGateway {
    fun handleStart()
}

internal interface AppGateway {
    fun requestNotificationPermission(callback: (Boolean) -> Unit)

    fun requestLocalNetworkPermission(callback: (Boolean) -> Unit)

    fun prepareVpn(request: VpnConsentRequest)
}

/** One start's wait for VPN consent. It settles once; the main thread shows no dialog for it after. */
internal class VpnConsentRequest(private val answer: (Boolean) -> Unit) {
    private val settled = AtomicBoolean()

    val isLive: Boolean
        get() = !settled.get()

    fun settle(granted: Boolean) {
        if (withdraw()) answer(granted)
    }

    fun withdraw(): Boolean = settled.compareAndSet(false, true)

    fun refuse() = answer(false)
}

/**
 * The Slint UI asks for the VPN and notification permissions itself (UiBridge `vpn.start`), so a
 * start from the tile, a shortcut or always-on VPN goes to the UI while one is connected, and from
 * the saved shared state otherwise.
 */
internal object AndroidServiceStateHost : ServiceStateHost {
    override val scope: CoroutineScope
        get() = GlobalState

    override val runner: ServiceRunner
        get() = ServiceController.runner

    override val homeDirPath: String
        get() = GlobalState.application.filesDir.path

    override val sdkInt: Int
        get() = android.os.Build.VERSION.SDK_INT

    override fun log(message: String) = GlobalState.log(message)

    override fun showToast(message: String) = GlobalState.application.showToast(message)

    override fun updateNotificationParams(params: NotificationParams) =
        ServiceConfig.updateNotificationParams(params)

    override fun updateMitm(enabled: Boolean) = ServiceConfig.updateMitm(enabled)

    override fun loadSharedState(): SharedState = GlobalState.application.sharedState

    override fun isVpnPermissionGranted(): Boolean =
        VpnService.prepare(GlobalState.application) == null

    override fun tile(): TileGateway? =
        if (UiBridge.hasReadyUi) TileGateway(UiBridge::requestStart) else null

    override fun app(): AppGateway? = null

    override fun notifyStopped(failure: StartFailure?, stillCurrent: () -> Boolean) {
        UiBridge.reportStopped(failure?.code, stillCurrent)
    }

    override suspend fun quickSetup(initParams: String, setupParams: String): Result<String> =
        ServiceController.quickSetup(initParams, setupParams)
}
