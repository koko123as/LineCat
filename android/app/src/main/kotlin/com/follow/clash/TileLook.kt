package com.follow.clash

import android.service.quicksettings.Tile

/**
 * What the Quick Settings tile shows for a run state. A transition shows the state it is heading
 * to and says so in the subtitle, so a tap reads at once and the tile stays tappable: a second
 * tap during a slow start is a latest-wins stop, which `STATE_UNAVAILABLE` would swallow.
 */
data class TileLook(val state: Int, val subtitle: String?)

fun tileLook(runState: RunState): TileLook = when (runState) {
    RunState.STARTED -> TileLook(Tile.STATE_ACTIVE, null)
    RunState.STARTING -> TileLook(Tile.STATE_ACTIVE, "启动中…")
    RunState.STOPPING -> TileLook(Tile.STATE_INACTIVE, "停止中…")
    RunState.STOPPED -> TileLook(Tile.STATE_INACTIVE, null)
}
