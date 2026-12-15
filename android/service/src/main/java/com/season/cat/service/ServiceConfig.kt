package com.season.cat.service

import com.season.cat.service.models.NotificationParams
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

object ServiceConfig {
    private val mutableNotificationParams = MutableStateFlow(NotificationParams())
    private val mutableMitm = MutableStateFlow(false)

    val notificationParams = mutableNotificationParams.asStateFlow()

    val mitm = mutableMitm.asStateFlow()

    fun updateNotificationParams(params: NotificationParams) {
        mutableNotificationParams.value = params
    }

    fun updateMitm(enabled: Boolean) {
        mutableMitm.value = enabled
    }
}
