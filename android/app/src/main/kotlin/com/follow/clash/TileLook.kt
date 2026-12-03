package com.follow.clash

import android.service.quicksettings.Tile

/**
 * What the Quick Settings tile shows for a run state. As FlClash's TileService, a transition is
 * `STATE_UNAVAILABLE`: the system delivers no tap to it, so a second tap during a slow start
 * cannot queue a stop behind it; the notification's stop action and the app still stop it.
 */
data class TileLook(val state: Int, val subtitle: String?)

fun tileLook(runState: RunState): TileLook = when (runState) {
    RunState.STARTED -> TileLook(Tile.STATE_ACTIVE, null)
    RunState.STARTING -> TileLook(Tile.STATE_UNAVAILABLE, "启动中…")
    RunState.STOPPING -> TileLook(Tile.STATE_UNAVAILABLE, "停止中…")
    RunState.STOPPED -> TileLook(Tile.STATE_INACTIVE, null)
}
