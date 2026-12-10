package com.follow.clash

import com.follow.clash.common.GlobalState
import com.follow.clash.models.SharedState
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

object ServiceState {
    private val machine = ServiceStateMachine(AndroidServiceStateHost)

    val runState = machine.runState

    init {
        // Some ROMs (Flyme) skip onStartListening on a shade pull, so ask for a redraw on change.
        GlobalState.launch(Dispatchers.Main) {
            runState.collect { TileService.requestUpdate(GlobalState.application) }
        }
    }

    val isRunRequested: Boolean
        get() = machine.isRunRequested

    suspend fun handleToggleAction() {
        if (UiBridge.cancelPendingStart()) return
        machine.handleToggleAction()
    }

    suspend fun handleStartAction() = machine.handleStartAction()

    suspend fun handleStopAction() {
        UiBridge.cancelPendingStart()
        machine.handleStopAction()
    }

    /** The agent leaves an excluded Wi-Fi: the run it parked starts natively, without a toast. */
    suspend fun resumeFromPark() = machine.handleResumeAction()

    suspend fun handleVpnRevokeAction() = machine.handleVpnRevokeAction()

    suspend fun awaitRunTime(): Long = machine.awaitRunTime()

    fun requestStart(): Deferred<Boolean> = machine.requestStart()

    fun requestStop(): Deferred<Boolean> {
        UiBridge.cancelPendingStart()
        return machine.requestStop()
    }

    fun syncSharedState(state: SharedState) = machine.syncSharedState(state)

    internal fun captureRequestToken(): RunRequest = machine.captureRequestToken()

    internal suspend fun handleServiceLost(token: RunRequest) = machine.handleServiceLost(token)
}
