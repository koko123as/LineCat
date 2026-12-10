package com.follow.clash.core.mobile

import com.follow.clash.core.FrameReceiver
import com.follow.clash.core.KernelLoader
import com.follow.clash.core.PlatformHost

object Mobile {
    init {
        System.loadLibrary("core_jni")
        KernelLoader.start()
    }

    fun touch() {}

    // 0 once the Core runs; see `start_core` in android/core/jni.
    @JvmStatic
    external fun startCore(path: String?): Int

    // 0 once the background agent runs beside the Core; see `start_agent` in android/core/jni.
    @JvmStatic
    external fun startAgent(home: String): Int

    @JvmStatic
    external fun openSession(receiver: FrameReceiver): Long

    @JvmStatic
    external fun sendFrame(
        session: Long,
        frame: ByteArray,
    ): Boolean

    @JvmStatic
    external fun closeSession(session: Long)

    @JvmStatic
    external fun setPlatformHost(host: PlatformHost?)

    @JvmStatic
    external fun adoptFd(fd: Int): Long
}
