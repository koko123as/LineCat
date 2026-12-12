package com.follow.clash

import com.follow.clash.common.BroadcastAction
import com.follow.clash.common.GlobalState
import com.follow.clash.models.RunObservation
import com.follow.clash.models.SharedState
import com.follow.clash.service.models.VpnOptions
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

object ServiceState {
    internal val machine = ServiceStateMachine(AndroidServiceStateHost)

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

    suspend fun handleBroadcast(action: BroadcastAction, extra: (String) -> Long?) =
        machine.handleBroadcast(action, extra)

    suspend fun awaitRunTime(): Long = machine.awaitRunTime()

    /** Settles to the run adopted for this command, or null. */
    fun requestStart(options: VpnOptions): Deferred<RunObservation?> = machine.requestStart(options)

    /** Takes the running service down and starts it again with [options], as one request. */
    fun requestRestart(options: VpnOptions): Deferred<RunObservation?> =
        machine.requestRestart(options)

    fun requestStop(): Deferred<Boolean> {
        UiBridge.cancelPendingStart()
        return machine.requestStop()
    }

    fun syncSharedState(state: SharedState) = machine.applySharedState(state)
}
