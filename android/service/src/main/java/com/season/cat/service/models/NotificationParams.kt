package com.season.cat.service.models

data class NotificationParams(
    val title: String = "SeasonCat",
    val stopText: String = "STOP",
    val onlyStatisticsProxy: Boolean = false,
    val showStopAction: Boolean = true,
)
