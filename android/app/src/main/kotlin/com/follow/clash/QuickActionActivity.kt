package com.follow.clash

import android.app.Activity
import android.content.Intent
import android.net.VpnService
import android.os.Bundle
import androidx.core.content.pm.ShortcutManagerCompat
import com.follow.clash.common.GlobalState
import com.follow.clash.common.QuickAction
import com.follow.clash.common.action
import com.follow.clash.common.shortcutId
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.launch

class QuickActionActivity : Activity() {
    // The action held back until the VPN consent dialog answers.
    private var awaitingConsent: QuickAction? = null
    private var consentId = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Recreated while the consent dialog is up: its result still comes back here.
        val restored = savedInstanceState?.getString(STATE_AWAITING)
            ?.let { name -> QuickAction.entries.firstOrNull { it.name == name } }
        if (restored != null) {
            awaitingConsent = restored
            consentId = savedInstanceState?.getInt(STATE_CONSENT) ?: 0
            if (consentId != 0 && consentId != cancelledConsent.get()) {
                pendingConsent.compareAndSet(0, consentId)
            }
            return
        }
        handle(intent)
        if (awaitingConsent == null) finish()
    }

    // A caller that repeats an action before this instance is gone reaches it here, not onCreate.
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        awaitingConsent?.let { outState.putString(STATE_AWAITING, it.name) }
        outState.putInt(STATE_CONSENT, consentId)
    }

    override fun onDestroy() {
        if (isFinishing && consentId != 0) pendingConsent.compareAndSet(consentId, 0)
        super.onDestroy()
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode != VPN_CONSENT_REQUEST) {
            super.onActivityResult(requestCode, resultCode, data)
            return
        }
        val action = awaitingConsent
        awaitingConsent = null
        // A STOP while the dialog was up cancelled this start.
        val current = consentId != 0 && pendingConsent.compareAndSet(consentId, 0)
        consentId = 0
        if (action != null && current) {
            if (resultCode == RESULT_OK) {
                dispatch(action)
            } else {
                GlobalState.application.showToast(VPN_PERMISSION_MESSAGE)
            }
        }
        finish()
    }

    private fun handle(intent: Intent) {
        val action = QuickAction.entries.firstOrNull { it.action == intent.action } ?: return
        // A repeated tap while a dialog is up, in this instance or another, must not start behind it.
        if (action != QuickAction.STOP && (awaitingConsent != null || pendingConsent.get() != 0)) return
        ShortcutManagerCompat.reportShortcutUsed(this, action.shortcutId)
        // Android 10+ blocks background activity starts, so the VPN consent is asked here,
        // while this activity is still in front, not later by the UI or the service.
        val consent = consentIntent(action)
        if (consent != null && askConsent(action, consent)) return
        dispatch(action)
        if (action == QuickAction.STOP) {
            val cancelled = pendingConsent.getAndSet(0)
            if (cancelled != 0) cancelledConsent.set(cancelled)
        }
        if (action == QuickAction.STOP && awaitingConsent != null) {
            awaitingConsent = null
            finish()
        }
    }

    private fun askConsent(action: QuickAction, consent: Intent): Boolean {
        val id = consentIds.incrementAndGet()
        // Another instance's dialog is already up: this trigger is dropped.
        if (!pendingConsent.compareAndSet(0, id)) return true
        return runCatching { startActivityForResult(consent, VPN_CONSENT_REQUEST) }
            .onSuccess {
                awaitingConsent = action
                consentId = id
            }
            .onFailure { pendingConsent.compareAndSet(id, 0) }
            .isSuccess
    }

    private fun dispatch(action: QuickAction) {
        GlobalState.launch {
            when (action) {
                QuickAction.START -> ServiceState.handleStartAction()
                QuickAction.STOP -> ServiceState.handleStopAction()
                QuickAction.TOGGLE -> ServiceState.handleToggleAction()
            }
        }
    }

    /** The consent dialog to show first, or null when this action starts nothing that needs it. */
    private fun consentIntent(action: QuickAction): Intent? {
        val starts = when (action) {
            QuickAction.START -> !ServiceState.isRunRequested
            // The toggle cancels a UI start still waiting on its prompts instead of starting.
            QuickAction.TOGGLE -> !ServiceState.isRunRequested && !UiBridge.isStartWaiting
            QuickAction.STOP -> false
        }
        if (!starts) return null
        // No saved options yet: a UI that is up starts with its own (VPN by default); without
        // one the start reports the missing config, so no dialog first.
        val vpn = GlobalState.application.sharedState.vpnOptions?.enable ?: UiBridge.hasUi
        if (!vpn) return null
        return runCatching { VpnService.prepare(this) }.getOrNull()
    }

    private companion object {
        const val VPN_CONSENT_REQUEST = 0x5651
        const val STATE_AWAITING = "awaitingConsent"
        const val STATE_CONSENT = "consentId"

        // Process-wide, since each quick intent opens a new instance (MULTIPLE_TASK).
        val consentIds = AtomicInteger(0)

        // The dialog whose OK may still start; 0 when none.
        val pendingConsent = AtomicInteger(0)

        // The last one a STOP cancelled, so a recreated instance does not revive it.
        val cancelledConsent = AtomicInteger(0)
    }
}
