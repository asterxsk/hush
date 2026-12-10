package com.asterxsk.hush

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService

/**
 * Quick Settings tile for 1-tap toggling of Hush's floating dictation service.
 *
 * - Turning OFF works immediately via [HushAccessibilityService.disableIfRunning] (no ADB needed).
 * - Turning ON works in 1 tap via [AccessibilityAutoToggle.enableService] when `WRITE_SECURE_SETTINGS`
 *   has been granted, and otherwise opens Android's Accessibility Settings cleanly.
 */
class HushTileService : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        refreshTile()
    }

    override fun onClick() {
        super.onClick()
        val isOn = HushAccessibilityService.enabled.value
        if (isOn) {
            SensitiveAppWatchService.stop(this)
            AccessibilityAutoToggle.disableService(this)
            refreshTile(forceState = Tile.STATE_INACTIVE, forceSubtitle = "Off")
            return
        }

        if (AccessibilityAutoToggle.hasWriteSecureSettings(this) &&
            AccessibilityAutoToggle.enableService(this, forceToggleIfStale = true)
        ) {
            SensitiveAppWatchService.stop(this)
            refreshTile(forceState = Tile.STATE_ACTIVE, forceSubtitle = "On")
            return
        }

        val intent = AccessibilityAutoToggle.accessibilitySettingsIntent(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val pending = PendingIntent.getActivity(
                this,
                4,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            startActivityAndCollapse(pending)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }

    private fun refreshTile(forceState: Int? = null, forceSubtitle: String? = null) {
        val tile = qsTile ?: return
        val isOn = HushAccessibilityService.enabled.value
        val pausedApp = SensitiveAppWatchService.pausedForApp.value
        tile.label = "Hush"
        tile.state = forceState ?: if (isOn) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            tile.subtitle = forceSubtitle ?: when {
                isOn -> "On"
                pausedApp != null -> "Paused"
                else -> "Off"
            }
        }
        tile.updateTile()
    }

    companion object {
        fun requestListeningState(context: Context) {
            runCatching {
                requestListeningState(
                    context.applicationContext,
                    ComponentName(context.applicationContext, HushTileService::class.java),
                )
            }
        }
    }
}
