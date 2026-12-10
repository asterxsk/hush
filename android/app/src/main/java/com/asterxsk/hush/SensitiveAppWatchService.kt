package com.asterxsk.hush

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.app.usage.UsageEvents
import android.app.usage.UsageStatsManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * Temporary foreground watcher launched right before [HushAccessibilityService] disables itself
 * for a banking, UPI, or other sensitive app.
 *
 * While the sensitive app is open, this service monitors [UsageStatsManager] events (only when
 * the screen is on and unlocked) and automatically re-enables [HushAccessibilityService] via
 * [AccessibilityAutoToggle] as soon as the user exits to a non-sensitive app. It stops itself
 * immediately afterward so there is zero ongoing battery impact during normal use.
 */
class SensitiveAppWatchService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var watchJob: Job? = null
    private var tracker: SensitiveAppExitTracker? = null
    private var initialQueryStartMs: Long = 0L
    private var watchStartedElapsedMs: Long = 0L
    private var pausedLabel: String = "a banking or payment app"
    private var screenReceiverRegistered = false

    private val screenReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            when (intent?.action) {
                Intent.ACTION_SCREEN_OFF -> tracker?.onScreenOff()
                Intent.ACTION_USER_PRESENT, Intent.ACTION_SCREEN_ON -> {
                    val km = getSystemService(KeyguardManager::class.java)
                    if (km?.isKeyguardLocked != true) {
                        tracker?.onScreenUnlocked(System.currentTimeMillis())
                    }
                }
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        registerScreenReceiver()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_RESUME_NOW -> {
                handleResumeNow()
                return START_NOT_STICKY
            }
            ACTION_STOP -> {
                stopWatching()
                return START_NOT_STICKY
            }
        }

        val pkg = intent?.getStringExtra(EXTRA_PACKAGE).orEmpty()
        val label = appLabel(pkg) ?: "a banking or payment app"
        pausedLabel = label
        pausedForApp.value = label

        val hasSecure = AccessibilityAutoToggle.hasWriteSecureSettings(this)
        val hasUsage = AccessibilityAutoToggle.hasUsageAccess(this)

        // Always enter foreground immediately to satisfy Android's startForegroundService contract.
        startForegroundCompat(buildWatchingNotification(label, hasSecure, hasUsage))

        // If Usage Access isn't granted, we cannot detect when the banking app closes — stop the
        // foreground service cleanly and leave a single actionable notification instead.
        if (!hasUsage) {
            postManualResumeNotification(
                title = "Hush paused for $label",
                text = if (hasSecure) {
                    "Tap Resume now when you finish your payment, or allow Usage Access for automatic resume."
                } else {
                    "Tap to turn Hush back on when done · Set up Auto-Resume in Hush → Advanced"
                },
                hasSecure = hasSecure,
            )
            stopSelfCleanly(keepPausedState = true)
            return START_NOT_STICKY
        }

        val settings = HushEngineController.settings
        val extras = SensitiveApps.parsePackageList(settings.string(SensitiveApps.PREF_EXTRA_PACKAGES))
        val excluded = SensitiveApps.parsePackageList(settings.string(SensitiveApps.PREF_EXCLUDED_PACKAGES))

        val now = System.currentTimeMillis()
        initialQueryStartMs = (intent?.getLongExtra(EXTRA_STARTED_AT_MS, now) ?: now) - 500L
        watchStartedElapsedMs = SystemClock.elapsedRealtime()
        tracker = SensitiveAppExitTracker(
            initialSensitivePackage = pkg,
            ownPackage = packageName,
            extraPackages = extras,
            excludedPackages = excluded,
        )

        startWatchLoop()
        return START_NOT_STICKY
    }

    private fun startWatchLoop() {
        watchJob?.cancel()
        watchJob = scope.launch {
            val usm = getSystemService(UsageStatsManager::class.java)
            val pm = getSystemService(PowerManager::class.java)
            val km = getSystemService(KeyguardManager::class.java)

            if (usm == null) {
                finishWithoutAutoResume()
                return@launch
            }

            while (isActive) {
                // If Hush was re-enabled externally (Quick Settings tile, shortcut, Settings), stop.
                if (HushAccessibilityService.enabled.value) {
                    stopWatching()
                    return@launch
                }

                // Safety bound so the watcher can never linger indefinitely.
                if (SystemClock.elapsedRealtime() - watchStartedElapsedMs > MAX_WATCH_MS) {
                    finishWithoutAutoResume()
                    return@launch
                }

                val interactive = pm?.isInteractive ?: true
                val locked = km?.isKeyguardLocked ?: false
                val currentTracker = tracker ?: return@launch

                if (!interactive || locked) {
                    currentTracker.onScreenOff()
                    delay(SCREEN_OFF_POLL_MS)
                    continue
                }

                val now = System.currentTimeMillis()
                val queryStart = currentTracker.nextQueryStartMs(initialQueryStartMs).coerceAtLeast(now - 60_000L)
                val activeIme = AccessibilityAutoToggle.activeImePackage(this@SensitiveAppWatchService)
                val previousSensitive = currentTracker.activeSensitivePackage

                runCatching {
                    val events = usm.queryEvents(queryStart, now)
                    val ev = UsageEvents.Event()
                    while (events.hasNextEvent()) {
                        events.getNextEvent(ev)
                        val pkg = ev.packageName ?: continue
                        currentTracker.onEvent(
                            UsageEventRecord(
                                timestampMs = ev.timeStamp,
                                packageName = pkg,
                                eventType = ev.eventType,
                            ),
                            activeImePackage = activeIme,
                        )
                    }
                }

                // If user hopped directly to another banking/UPI app, update the quiet status text.
                if (currentTracker.activeSensitivePackage != previousSensitive) {
                    val newLabel = appLabel(currentTracker.activeSensitivePackage)
                    if (newLabel != null && newLabel != pausedLabel) {
                        pausedLabel = newLabel
                        pausedForApp.value = newLabel
                        updateWatchingNotification()
                    }
                }

                if (currentTracker.shouldResume(now, isScreenInteractive = true, isKeyguardLocked = false)) {
                    attemptAutoResume()
                    return@launch
                }

                delay(ACTIVE_POLL_MS)
            }
        }
    }

    private suspend fun attemptAutoResume() {
        val hasSecure = AccessibilityAutoToggle.hasWriteSecureSettings(this)
        if (!hasSecure) {
            finishWithoutAutoResume()
            return
        }

        // Attempt 1: normal enable via WRITE_SECURE_SETTINGS.
        if (AccessibilityAutoToggle.enableService(this, forceToggleIfStale = false)) {
            if (waitForAccessibilityConnected(timeoutMs = 3_000L)) {
                stopWatching()
                return
            }
        }

        // Attempt 2: force strip & re-add in case SettingsProvider still held a stale entry.
        if (AccessibilityAutoToggle.enableService(this, forceToggleIfStale = true)) {
            if (waitForAccessibilityConnected(timeoutMs = 2_500L)) {
                stopWatching()
                return
            }
        }

        // OEM blocked programmatic re-enable despite WRITE_SECURE_SETTINGS: fall back cleanly.
        finishWithoutAutoResume()
    }

    private suspend fun waitForAccessibilityConnected(timeoutMs: Long): Boolean {
        val deadline = SystemClock.elapsedRealtime() + timeoutMs
        while (SystemClock.elapsedRealtime() < deadline) {
            if (HushAccessibilityService.enabled.value) return true
            delay(150L)
        }
        return HushAccessibilityService.enabled.value
    }

    private fun handleResumeNow() {
        val hasSecure = AccessibilityAutoToggle.hasWriteSecureSettings(this)
        startForegroundCompat(buildWatchingNotification(pausedLabel, hasSecure = hasSecure, hasUsage = true))
        if (hasSecure) {
            watchJob?.cancel()
            watchJob = scope.launch {
                attemptAutoResume()
            }
        } else {
            stopSelfCleanly(keepPausedState = false)
        }
    }

    private fun finishWithoutAutoResume() {
        val hasSecure = AccessibilityAutoToggle.hasWriteSecureSettings(this)
        postManualResumeNotification(
            title = "Left $pausedLabel — tap to turn Hush back on",
            text = if (hasSecure) {
                "Android blocked automatic resume on this device. Tap to turn Hush back on."
            } else {
                "Tap to re-enable Hush · Set up Auto-Resume in Hush → Advanced for hands-free resume"
            },
            hasSecure = false,
        )
        stopSelfCleanly(keepPausedState = true)
    }

    private fun stopWatching() {
        watchJob?.cancel()
        watchJob = null
        pausedForApp.value = null
        cancelResumeNotification(this)
        HushTileService.requestListeningState(this)
        stopForegroundCompat()
        stopSelf()
    }

    private fun stopSelfCleanly(keepPausedState: Boolean) {
        watchJob?.cancel()
        watchJob = null
        if (!keepPausedState) pausedForApp.value = null
        HushTileService.requestListeningState(this)
        stopForegroundCompat()
        stopSelf()
    }

    private fun startForegroundCompat(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(WATCH_NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(WATCH_NOTIFICATION_ID, notification)
        }
    }

    private fun stopForegroundCompat() {
        runCatching { stopForeground(STOP_FOREGROUND_REMOVE) }
    }

    private fun updateWatchingNotification() {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val hasSecure = AccessibilityAutoToggle.hasWriteSecureSettings(this)
        val hasUsage = AccessibilityAutoToggle.hasUsageAccess(this)
        nm.notify(WATCH_NOTIFICATION_ID, buildWatchingNotification(pausedLabel, hasSecure, hasUsage))
    }

    private fun ensureWatchChannel() {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        nm.createNotificationChannel(
            NotificationChannel(WATCH_CHANNEL_ID, "Banking app auto-pause", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Quiet status shown while Hush waits for a banking or UPI app to close"
                setSound(null, null)
                enableVibration(false)
            },
        )
    }

    private fun ensureResumeChannel() {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        nm.createNotificationChannel(
            NotificationChannel(RESUME_CHANNEL_ID, "Resume Hush", NotificationManager.IMPORTANCE_DEFAULT).apply {
                description = "Reminder to turn Hush back on if automatic resume is not set up"
                setSound(null, null)
            },
        )
    }

    private fun buildWatchingNotification(label: String, hasSecure: Boolean, hasUsage: Boolean): Notification {
        ensureWatchChannel()
        val actionIntent = if (hasSecure) {
            PendingIntent.getForegroundService(
                this,
                1,
                Intent(this, SensitiveAppWatchService::class.java).setAction(ACTION_RESUME_NOW),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        } else {
            PendingIntent.getActivity(
                this,
                1,
                AccessibilityAutoToggle.accessibilitySettingsIntent(this),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        }
        val body = when {
            hasSecure && hasUsage -> "Turns back on automatically when you leave"
            hasUsage -> "Will prompt you to turn back on when you leave"
            else -> "Tap Resume now when you finish"
        }
        return Notification.Builder(this, WATCH_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_hush_tile)
            .setContentTitle("Hush paused for $label")
            .setContentText(body)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(actionIntent)
            .addAction(
                Notification.Action.Builder(
                    null,
                    if (hasSecure) "Resume now" else "Turn back on",
                    actionIntent,
                ).build(),
            )
            .build()
    }

    private fun postManualResumeNotification(title: String, text: String, hasSecure: Boolean) {
        runCatching {
            ensureResumeChannel()
            val nm = getSystemService(NotificationManager::class.java) ?: return
            val tapIntent = if (hasSecure) {
                PendingIntent.getForegroundService(
                    this,
                    2,
                    Intent(this, SensitiveAppWatchService::class.java).setAction(ACTION_RESUME_NOW),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
            } else {
                PendingIntent.getActivity(
                    this,
                    2,
                    AccessibilityAutoToggle.accessibilitySettingsIntent(this),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
            }
            val notification = Notification.Builder(this, RESUME_CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_hush_tile)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(Notification.BigTextStyle().bigText(text))
                .setContentIntent(tapIntent)
                .setAutoCancel(true)
                .build()
            nm.notify(RESUME_NOTIFICATION_ID, notification)
        }
    }

    private fun appLabel(pkg: String): String? = runCatching {
        if (pkg.isBlank()) return null
        packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString()
    }.getOrNull()?.takeIf { it.isNotBlank() }

    private fun registerScreenReceiver() {
        if (screenReceiverRegistered) return
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_USER_PRESENT)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            registerReceiver(screenReceiver, filter, RECEIVER_NOT_EXPORTED)
        } else {
            registerReceiver(screenReceiver, filter)
        }
        screenReceiverRegistered = true
    }

    override fun onDestroy() {
        watchJob?.cancel()
        scope.cancel()
        if (screenReceiverRegistered) {
            runCatching { unregisterReceiver(screenReceiver) }
            screenReceiverRegistered = false
        }
        super.onDestroy()
    }

    companion object {
        val pausedForApp = MutableStateFlow<String?>(null)

        private const val EXTRA_PACKAGE = "sensitive_package"
        private const val EXTRA_STARTED_AT_MS = "started_at_ms"
        private const val ACTION_RESUME_NOW = "com.asterxsk.hush.ACTION_RESUME_NOW"
        private const val ACTION_STOP = "com.asterxsk.hush.ACTION_STOP_WATCH"

        private const val WATCH_CHANNEL_ID = "hush_watch_paused"
        private const val RESUME_CHANNEL_ID = "hush_paused"
        private const val WATCH_NOTIFICATION_ID = 4202
        private const val RESUME_NOTIFICATION_ID = 4201

        private const val ACTIVE_POLL_MS = 600L
        private const val SCREEN_OFF_POLL_MS = 2_500L
        private const val MAX_WATCH_MS = 45 * 60 * 1000L

        fun start(context: Context, sensitivePackage: String) {
            val intent = Intent(context, SensitiveAppWatchService::class.java)
                .putExtra(EXTRA_PACKAGE, sensitivePackage)
                .putExtra(EXTRA_STARTED_AT_MS, System.currentTimeMillis())
            val started = runCatching {
                context.startForegroundService(intent)
                true
            }.getOrDefault(false)
            if (!started) {
                // Rare OEM fallback if background FGS start was rejected: post a direct resume notification.
                pausedForApp.value = sensitivePackage
                postFallbackNotification(context, sensitivePackage)
            }
        }

        fun stop(context: Context) {
            pausedForApp.value = null
            cancelResumeNotification(context)
            runCatching { context.stopService(Intent(context, SensitiveAppWatchService::class.java)) }
        }

        fun cancelResumeNotification(context: Context) {
            runCatching {
                val nm = context.getSystemService(NotificationManager::class.java)
                nm?.cancel(RESUME_NOTIFICATION_ID)
                nm?.cancel(WATCH_NOTIFICATION_ID)
            }
        }

        private fun postFallbackNotification(context: Context, pkg: String) {
            runCatching {
                val nm = context.getSystemService(NotificationManager::class.java) ?: return
                nm.createNotificationChannel(
                    NotificationChannel(RESUME_CHANNEL_ID, "Resume Hush", NotificationManager.IMPORTANCE_DEFAULT).apply {
                        setSound(null, null)
                    },
                )
                val label = runCatching {
                    context.packageManager.getApplicationLabel(context.packageManager.getApplicationInfo(pkg, 0)).toString()
                }.getOrNull()?.takeIf { it.isNotBlank() } ?: "a banking or payment app"
                val open = PendingIntent.getActivity(
                    context,
                    3,
                    AccessibilityAutoToggle.accessibilitySettingsIntent(context),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
                val notification = Notification.Builder(context, RESUME_CHANNEL_ID)
                    .setSmallIcon(R.drawable.ic_hush_tile)
                    .setContentTitle("Hush paused for $label")
                    .setContentText("Tap to turn Hush back on when you're done")
                    .setContentIntent(open)
                    .setAutoCancel(true)
                    .build()
                nm.notify(RESUME_NOTIFICATION_ID, notification)
            }
        }
    }
}
