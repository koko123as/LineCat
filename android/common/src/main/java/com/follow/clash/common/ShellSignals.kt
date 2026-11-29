package com.follow.clash.common

// Run facts only Android sees, forwarded in order to the Rust UI; the newest wait for a late one.
object ShellSignals {
    private const val KEEP = 32
    private val events = ArrayDeque<Map<String, Any?>>()
    private var seq = 0L

    @Volatile
    var sink: ((Map<String, Any?>) -> Unit)? = null

    fun cause(
        cause: String,
        detail: String = "",
    ) = emit(mapOf("kind" to "cause", "value" to cause, "detail" to detail))

    fun state(
        state: String,
        startedAt: Long,
        vpn: Boolean,
    ) = emit(mapOf("kind" to "state", "value" to state, "startedAt" to startedAt, "vpn" to vpn))

    fun emit(
        fields: Map<String, Any?>,
        now: Long = System.currentTimeMillis(),
    ) {
        val event =
            synchronized(this) {
                (fields + mapOf("seq" to ++seq, "time" to now)).also {
                    events.addLast(it)
                    while (events.size > KEEP) events.removeFirst()
                }
            }
        sink?.invoke(event)
    }

    @Synchronized
    fun snapshot(): List<Map<String, Any?>> = events.toList()
}
