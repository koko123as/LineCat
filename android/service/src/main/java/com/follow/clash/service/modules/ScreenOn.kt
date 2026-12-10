package com.follow.clash.service.modules

import android.app.Service
import android.content.Intent
import android.os.PowerManager
import androidx.core.content.getSystemService
import com.follow.clash.common.receiveBroadcastFlow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onStart

// SystemUI, an app, sends USER_PRESENT, which a receiver that is not exported never gets.
internal fun screenOnFlow(service: Service): Flow<Boolean> =
    service.receiveBroadcastFlow(exported = true) {
        addAction(Intent.ACTION_SCREEN_ON)
        addAction(Intent.ACTION_SCREEN_OFF)
        addAction(Intent.ACTION_USER_PRESENT)
    }.map { intent ->
        intent.action != Intent.ACTION_SCREEN_OFF
    }.onStart {
        emit(service.getSystemService<PowerManager>()?.isInteractive ?: true)
    }
