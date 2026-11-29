package com.follow.clash

import android.service.quicksettings.Tile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class TileLookTest {
    @Test
    fun `a settled run shows on or off with the system's own subtitle`() {
        assertEquals(TileLook(Tile.STATE_ACTIVE, null), tileLook(RunState.STARTED))
        assertEquals(TileLook(Tile.STATE_INACTIVE, null), tileLook(RunState.STOPPED))
    }

    @Test
    fun `a transition shows where it is heading and stays tappable`() {
        assertEquals(TileLook(Tile.STATE_ACTIVE, "启动中…"), tileLook(RunState.STARTING))
        assertEquals(TileLook(Tile.STATE_INACTIVE, "停止中…"), tileLook(RunState.STOPPING))
        RunState.entries.forEach { assertNotEquals(Tile.STATE_UNAVAILABLE, tileLook(it).state) }
    }
}
