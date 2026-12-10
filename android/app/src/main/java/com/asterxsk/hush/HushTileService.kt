package com.asterxsk.hush

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService

/**
 * Quick Settings tile for Hush's optional Floating Button (Accessibility Service).
 *
 * - Tapping while ON disables the Accessibility Service immediately (useful before opening strict
 *   UPI/banking apps like super.money if you prefer Floating Button over Voice Keyboard).
 * - Tapping while OFF opens Android's Accessibility Settings cleanly so you can turn it back on.
 */
class HushTileService : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        refreshTile()
    }

    override fun onClick() {
        super.onClick()
        if (HushAccessibilityService.enabled.value) {
            HushAccessibilityService.disableIfRunning()
            refreshTile(forceState = Tile.STATE_INACTIVE, forceSubtitle = "Off")
            return
        }

        val intent = HushAccessibilityService.accessibilitySettingsIntent(this)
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
        tile.label = "Hush Pill"
        tile.state = forceState ?: if (isOn) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            tile.subtitle = forceSubtitle ?: if (isOn) "On" else "Off"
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
