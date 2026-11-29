package com.follow.clash.common

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ShellSignalsTest {
    @Test
    fun `signals keep their order and only the newest wait for the UI`() {
        val heard = mutableListOf<Map<String, Any?>>()
        ShellSignals.sink = { heard.add(it) }
        try {
            repeat(40) { ShellSignals.cause("tile", "n$it") }
            val kept = ShellSignals.snapshot()
            assertEquals(32, kept.size)
            assertEquals("n39", kept.last()["detail"])
            val seqs = kept.map { it["seq"] as Long }
            assertTrue(seqs.zipWithNext().all { (a, b) -> b == a + 1 })
            assertEquals(40, heard.size)
            assertEquals("cause", heard.first()["kind"])
        } finally {
            ShellSignals.sink = null
        }
    }
}
