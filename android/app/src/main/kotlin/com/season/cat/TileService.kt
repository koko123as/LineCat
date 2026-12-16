package com.season.cat

import android.annotation.SuppressLint
import android.content.ComponentName
import android.content.Context
import android.os.Build
import android.service.quicksettings.Tile
import com.season.cat.common.GlobalState
import com.season.cat.common.QuickAction
import com.season.cat.common.quickIntent
import com.season.cat.common.toPendingIntent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class TileService : android.service.quicksettings.TileService() {
    private var scope: CoroutineScope? = null

    override fun onStartListening() {
        super.onStartListening()
        scope?.cancel()
        // Not Main.immediate: the state is published under the run lock, and updateTile calls the system.
        scope = CoroutineScope(SupervisorJob() + Dispatchers.Main).also { scope ->
            scope.launch {
                ServiceState.runState.collect(::updateTile)
            }
        }
    }

    // Always route through QuickActionActivity: startActivityAndCollapse is
    // what closes the shade, so toggling the service in place would leave
    // the panel open after a tap.
    override fun onClick() {
        super.onClick()
        openQuickAction()
    }

    override fun onStopListening() {
        scope?.cancel()
        scope = null
        super.onStopListening()
    }

    private fun updateTile(runState: RunState) {
        qsTile?.apply {
            state = when (runState) {
                RunState.STARTED -> Tile.STATE_ACTIVE
                RunState.STARTING, RunState.STOPPING -> Tile.STATE_UNAVAILABLE
                RunState.STOPPED -> Tile.STATE_INACTIVE
            }
            updateTile()
        }
    }

    @SuppressLint("StartActivityAndCollapseDeprecated")
    private fun openQuickAction() {
        val intent = QuickAction.TOGGLE.quickIntent
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startActivityAndCollapse(intent.toPendingIntent)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }

    companion object {
        /**
         * The tile only collects [ServiceState.runState] while SystemUI listens, so a switch made
         * inside the app would leave the cached tile stale until the shade is pulled down.
         * Asking SystemUI to bind on every change lets [onStartListening] repaint it.
         */
        fun syncWithRunState(context: Context) {
            val component = ComponentName(context, TileService::class.java)
            GlobalState.launch {
                // A StateFlow already skips repeats, so every value here is a change.
                ServiceState.runState.collect {
                    try {
                        android.service.quicksettings.TileService.requestListeningState(context, component)
                    } catch (e: Exception) {
                        // Some OEMs throw here, e.g. when the tile was never added.
                        GlobalState.log("Unable to request tile listening state: $e")
                    }
                }
            }
        }
    }
}
