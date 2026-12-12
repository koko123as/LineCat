package com.follow.clash.models

import com.follow.clash.service.models.VpnOptions
import com.google.gson.JsonObject

data class SharedState(
    val startTip: String = "正在启动VPN…",
    val stopTip: String = "正在停止VPN…",
    val currentProfileName: String = "SeasonCat",
    val stopText: String = "暂停",
    val onlyStatisticsProxy: Boolean = false,
    val showStopAction: Boolean = true,
    val mitm: Boolean = false,
    val vpnOptions: VpnOptions? = null,
    // The Core's own setup params, handed on as the UI wrote them.
    val setupParams: JsonObject? = null,
)

data class RunObservation(val options: VpnOptions, val startedAt: Long)
