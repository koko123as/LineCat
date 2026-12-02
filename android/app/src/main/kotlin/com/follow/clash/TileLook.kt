package com.follow.clash

import android.service.quicksettings.Tile

/** What the Quick Settings tile shows for a run state; a transition is unavailable, as in FlClash rs. */
data class TileLook(val state: Int, val subtitle: String?)

fun tileLook(runState: RunState): TileLook = when (runState) {
    RunState.STARTED -> TileLook(Tile.STATE_ACTIVE, null)
    RunState.STARTING -> TileLook(Tile.STATE_UNAVAILABLE, "启动中…")
    RunState.STOPPING -> TileLook(Tile.STATE_UNAVAILABLE, "停止中…")
    RunState.STOPPED -> TileLook(Tile.STATE_INACTIVE, null)
}
