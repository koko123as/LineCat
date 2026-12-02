package com.follow.clash.service.models

data class NotificationParams(
    val title: String = "SeasonCat",
    val stopText: String = "暂停",
    val onlyStatisticsProxy: Boolean = false,
    val showStopAction: Boolean = true,
)
