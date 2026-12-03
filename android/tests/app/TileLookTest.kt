package com.follow.clash

import android.service.quicksettings.Tile
import org.junit.Assert.assertEquals
import org.junit.Test

class TileLookTest {
    @Test
    fun `a settled run shows on or off with the system's own subtitle`() {
        assertEquals(TileLook(Tile.STATE_ACTIVE, null), tileLook(RunState.STARTED))
        assertEquals(TileLook(Tile.STATE_INACTIVE, null), tileLook(RunState.STOPPED))
    }

    @Test
    fun `a transition is unavailable and says where it is heading`() {
        assertEquals(TileLook(Tile.STATE_UNAVAILABLE, "启动中…"), tileLook(RunState.STARTING))
        assertEquals(TileLook(Tile.STATE_UNAVAILABLE, "停止中…"), tileLook(RunState.STOPPING))
    }
}
