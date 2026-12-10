package com.asterxsk.hush

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SensitiveAppsTest {
    @Test
    fun matchesKnownPaymentBankingAndImportantApps() {
        assertTrue(SensitiveApps.isSensitive("money.super.payments"))
        assertTrue(SensitiveApps.isSensitive("com.google.android.apps.nbu.paisa.user"))
        assertTrue(SensitiveApps.isSensitive("com.phonepe.app"))
        assertTrue(SensitiveApps.isSensitive("net.one97.paytm"))
        assertTrue(SensitiveApps.isSensitive("in.org.npci.upiapp"))
        assertTrue(SensitiveApps.isSensitive("com.digilocker.android"))
        assertTrue(SensitiveApps.isSensitive("com.google.android.apps.authenticator2"))
        assertTrue(SensitiveApps.isSensitive("com.x8bit.bitwarden"))
        assertTrue(SensitiveApps.isSensitive("com.zerodha.kite3"))
    }

    @Test
    fun matchesBankAndUpiPackagesByName() {
        assertTrue(SensitiveApps.isSensitive("com.example.hdfcbank.mobile"))
        assertTrue(SensitiveApps.isSensitive("com.icici.bank.app"))
        assertTrue(SensitiveApps.isSensitive("com.somebank.upi"))
        assertTrue(SensitiveApps.isSensitive("in.example.upipay"))
        assertTrue(SensitiveApps.isSensitive("com.regional.netbanking"))
    }

    @Test
    fun respectsExtraAndExcludedPackages() {
        val extras = setOf("com.custom.nichebank")
        val excluded = setOf("com.google.android.apps.nbu.paisa.user")
        assertTrue(SensitiveApps.isSensitive("com.custom.nichebank", extraPackages = extras))
        assertFalse(SensitiveApps.isSensitive("com.google.android.apps.nbu.paisa.user", excludedPackages = excluded))
    }

    @Test
    fun ignoresOrdinaryAppsAndOwnPackage() {
        assertFalse(SensitiveApps.isSensitive("com.whatsapp"))
        assertFalse(SensitiveApps.isSensitive("com.android.chrome"))
        assertFalse(SensitiveApps.isSensitive("com.discord"))
        assertFalse(SensitiveApps.isSensitive("com.android.systemui"))
        assertFalse(SensitiveApps.isSensitive("com.example.cupid"))
        assertFalse(SensitiveApps.isSensitive(null))
        assertFalse(SensitiveApps.isSensitive(""))
        assertFalse(SensitiveApps.isSensitive("com.asterxsk.hush", ownPackage = "com.asterxsk.hush"))
    }

    @Test
    fun exitTrackerResumesAfterDebounceWhenLeavingSupermoney() {
        val tracker = SensitiveAppExitTracker(
            initialSensitivePackage = "money.super.payments",
            ownPackage = "com.asterxsk.hush",
            exitDebounceMs = 1_200L,
        )

        // Still inside super.money
        tracker.onEvent(UsageEventRecord(1_000L, "money.super.payments", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))
        assertFalse(tracker.shouldResume(2_500L, isScreenInteractive = true, isKeyguardLocked = false))

        // User leaves to home launcher
        tracker.onEvent(UsageEventRecord(3_000L, "money.super.payments", SensitiveAppExitTracker.EVENT_ACTIVITY_PAUSED))
        tracker.onEvent(UsageEventRecord(3_000L, "com.google.android.apps.nexuslauncher", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))

        // Before debounce -> wait
        assertFalse(tracker.shouldResume(3_800L, isScreenInteractive = true, isKeyguardLocked = false))
        // After debounce -> resume!
        assertTrue(tracker.shouldResume(4_200L, isScreenInteractive = true, isKeyguardLocked = false))
    }

    @Test
    fun exitTrackerIgnoresBiometricAndSystemOverlaysMidPayment() {
        val tracker = SensitiveAppExitTracker(
            initialSensitivePackage = "money.super.payments",
            ownPackage = "com.asterxsk.hush",
            exitDebounceMs = 1_200L,
        )

        // Biometric prompt / Play Services OTP / IME pops up while paying
        tracker.onEvent(UsageEventRecord(1_000L, "money.super.payments", SensitiveAppExitTracker.EVENT_ACTIVITY_PAUSED))
        tracker.onEvent(UsageEventRecord(1_050L, "com.android.systemui", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))
        tracker.onEvent(UsageEventRecord(1_100L, "com.google.android.gms", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))
        tracker.onEvent(
            UsageEventRecord(1_150L, "com.google.android.inputmethod.latin", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED),
            activeImePackage = "com.google.android.inputmethod.latin",
        )

        assertFalse(tracker.shouldResume(5_000L, isScreenInteractive = true, isKeyguardLocked = false))
    }

    @Test
    fun exitTrackerStaysPausedWhenSwitchingBetweenTwoBankingApps() {
        val tracker = SensitiveAppExitTracker(
            initialSensitivePackage = "money.super.payments",
            ownPackage = "com.asterxsk.hush",
            exitDebounceMs = 1_200L,
        )

        // Brief flash of launcher then straight into HDFC Bank
        tracker.onEvent(UsageEventRecord(1_000L, "com.google.android.apps.nexuslauncher", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))
        tracker.onEvent(UsageEventRecord(1_500L, "com.snapwork.hdfc", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))

        assertEquals("com.snapwork.hdfc", tracker.activeSensitivePackage)
        assertFalse(tracker.shouldResume(10_000L, isScreenInteractive = true, isKeyguardLocked = false))

        // Finally exit HDFC to WhatsApp
        tracker.onEvent(UsageEventRecord(11_000L, "com.snapwork.hdfc", SensitiveAppExitTracker.EVENT_ACTIVITY_PAUSED))
        tracker.onEvent(UsageEventRecord(11_020L, "com.whatsapp", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))
        assertTrue(tracker.shouldResume(12_300L, isScreenInteractive = true, isKeyguardLocked = false))
    }

    @Test
    fun exitTrackerHandlesScreenLockWithoutPrematureResume() {
        val tracker = SensitiveAppExitTracker(
            initialSensitivePackage = "money.super.payments",
            ownPackage = "com.asterxsk.hush",
            exitDebounceMs = 1_200L,
        )

        // Lock screen while inside super.money
        tracker.onEvent(UsageEventRecord(1_000L, "money.super.payments", SensitiveAppExitTracker.EVENT_ACTIVITY_PAUSED))
        tracker.onEvent(UsageEventRecord(1_010L, "android", SensitiveAppExitTracker.EVENT_SCREEN_NON_INTERACTIVE))
        assertFalse(tracker.shouldResume(10_000L, isScreenInteractive = false, isKeyguardLocked = true))

        // Unlock back into super.money (no non-sensitive app ever resumed)
        tracker.onEvent(UsageEventRecord(12_000L, "android", SensitiveAppExitTracker.EVENT_KEYGUARD_HIDDEN))
        assertFalse(tracker.shouldResume(15_000L, isScreenInteractive = true, isKeyguardLocked = false))
    }

    @Test
    fun exitTrackerResumesAfterUnlockWhenLeftBeforeLocking() {
        val tracker = SensitiveAppExitTracker(
            initialSensitivePackage = "money.super.payments",
            ownPackage = "com.asterxsk.hush",
            exitDebounceMs = 1_200L,
        )

        // Go home, then lock immediately before debounce finishes
        tracker.onEvent(UsageEventRecord(1_000L, "com.google.android.apps.nexuslauncher", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))
        tracker.onScreenOff()
        assertFalse(tracker.shouldResume(5_000L, isScreenInteractive = false, isKeyguardLocked = true))

        // Unlock later onto home screen
        tracker.onScreenUnlocked(10_000L)
        assertFalse(tracker.shouldResume(10_500L, isScreenInteractive = true, isKeyguardLocked = false))
        assertTrue(tracker.shouldResume(11_300L, isScreenInteractive = true, isKeyguardLocked = false))
    }

    @Test
    fun exitTrackerResumesImmediatelyWhenReturningToHush() {
        val tracker = SensitiveAppExitTracker(
            initialSensitivePackage = "money.super.payments",
            ownPackage = "com.asterxsk.hush",
            exitDebounceMs = 1_200L,
        )
        tracker.onEvent(UsageEventRecord(2_000L, "com.asterxsk.hush", SensitiveAppExitTracker.EVENT_ACTIVITY_RESUMED))
        assertTrue(tracker.shouldResume(2_010L, isScreenInteractive = true, isKeyguardLocked = false))
    }

    @Test
    fun enabledServicesListHandlesShortAndFullComponentFormats() {
        val pkg = "com.asterxsk.hush"
        val cls = "com.asterxsk.hush.HushAccessibilityService"

        assertFalse(EnabledServicesList.contains(null, pkg, cls))
        assertTrue(EnabledServicesList.contains("com.asterxsk.hush/.HushAccessibilityService", pkg, cls))
        assertTrue(EnabledServicesList.contains("com.other/.Svc:$pkg/$cls", pkg, cls))

        // Adding preserves existing services and deduplicates shortened form
        assertEquals(
            "com.google.android.marvin.talkback/.TalkBackService:$pkg/$cls",
            EnabledServicesList.add(
                "com.google.android.marvin.talkback/.TalkBackService:com.asterxsk.hush/.HushAccessibilityService",
                pkg,
                cls,
            ),
        )

        // Removing preserves other services intact
        assertEquals(
            "com.google.android.marvin.talkback/.TalkBackService",
            EnabledServicesList.remove(
                "com.google.android.marvin.talkback/.TalkBackService:com.asterxsk.hush/.HushAccessibilityService",
                pkg,
                cls,
            ),
        )
        assertEquals("", EnabledServicesList.remove("$pkg/$cls", pkg, cls))
    }
}
