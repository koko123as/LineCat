package com.follow.clash

import com.follow.clash.common.GlobalState
import com.follow.clash.common.ShellSignals
import com.follow.clash.models.SharedState
import kotlinx.coroutines.launch
import kotlinx.coroutines.Deferred

object ServiceState {
    private val machine = ServiceStateMachine(AndroidServiceStateHost)

    val runState = machine.runState

    init {
        GlobalState.launch {
            runState.collect { state ->
                val runtime = ServiceController.runtime
                ShellSignals.state(state.name, runtime?.startedAtMillis ?: 0L, runtime?.vpn ?: false)
                // The tile is an ACTIVE_TILE: the system binds it only when asked, not on each change.
                TileService.requestUpdate(GlobalState.application)
            }
        }
    }

    val isRunRequested: Boolean
        get() = machine.isRunRequested

    suspend fun handleToggleAction() = machine.handleToggleAction()

    suspend fun handleStartAction() = machine.handleStartAction()

    suspend fun handleStopAction() = machine.handleStopAction()

    suspend fun handleVpnRevokeAction() = machine.handleVpnRevokeAction()

    suspend fun awaitRunTime(): Long = machine.awaitRunTime()

    fun requestStart(): Deferred<Boolean> = machine.requestStart()

    fun requestStop(): Deferred<Boolean> = machine.requestStop()

    fun syncSharedState(state: SharedState) = machine.syncSharedState(state)

    internal fun captureRequestToken(): RunRequest = machine.captureRequestToken()

    internal suspend fun handleServiceLost(token: RunRequest) = machine.handleServiceLost(token)
}
