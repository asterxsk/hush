package com.asterxsk.hush

/**
 * Banking, UPI, wallet, finance, and high-security apps. Many of these refuse to work (or block
 * payments) while any third-party accessibility service is turned on, so Hush disables its
 * accessibility service when one comes to the foreground and watches for exit so it can turn
 * itself right back on.
 */
object SensitiveApps {
    const val PREF_EXTRA_PACKAGES = "sensitive_extra_packages"
    const val PREF_EXCLUDED_PACKAGES = "sensitive_excluded_packages"

    /** Known package names. Matching is exact. */
    val KNOWN_PACKAGES: Set<String> = setOf(
        // UPI apps and wallets (India)
        "money.super.payments", // super.money
        "com.google.android.apps.nbu.paisa.user", // Google Pay
        "com.phonepe.app",
        "com.phonepe.app.business",
        "net.one97.paytm",
        "com.paytm.business",
        "com.paytmmoney",
        "in.org.npci.upiapp", // BHIM
        "com.dreamplug.androidapp", // CRED
        "com.mobikwik_new",
        "com.freecharge.android",
        "com.enstage.wibmo.hdfc", // PayZapp (legacy)
        "com.hdfcbank.payzapp", // PayZapp
        "com.naviapp", // Navi
        "com.fampay.in", // FamApp
        "com.bharatpe.app",
        "indwin.c3.shareapp", // slice
        "com.myairtelapp", // Airtel Thanks / Payments Bank
        "com.jio.jiofinance", // JioFinance
        "money.jupiter", // Jupiter
        "com.epifi.paisa", // Fi Money
        "com.fpl.onecard", // OneCard
        "com.popclub.android", // POP UPI
        "in.gokiwi.kiwitpap", // Kiwi UPI
        "com.sbi.upi", // BHIM SBI Pay
        // Banks (India)
        "com.sbi.lotusintouch", // YONO SBI
        "com.sbi.SBIFreedomPlus", // YONO Lite SBI
        "com.snapwork.hdfc", // HDFC MobileBanking
        "com.hdfcbank.android.now", // HDFC Bank
        "com.csam.icici.bank.imobile", // iMobile Pay
        "com.axis.mobile", // Axis Mobile
        "com.msf.kbank.mobile", // Kotak
        "com.kotak811mobilebankingapp.instantsavingsupiscanandpayrecharge", // Kotak811
        "com.bankofbaroda.mconnect", // bob World
        "com.canarabank.mobility", // Canara ai1
        "com.idfcfirstbank.optimus", // IDFC FIRST
        "com.unionbank.ecommerce.mobile.android", // Vyom
        "com.indusind.indie", // INDIE by IndusInd
        "com.fss.indus", // IndusMobile
        "com.rblbank.mobank", // RBL MoBank
        "com.yesbank.yesonline",
        "in.irisbyyes.app", // IRIS by YES BANK
        "com.fedmobile", // FedMobile
        // Broking & finance (India)
        "com.zerodha.kite3",
        "com.nextbillion.groww",
        "in.upstox.app",
        "in.upstox.pro",
        "com.msf.angelmobile",
        "com.indwealth",
        // Government, authenticators & password managers
        "com.digilocker.android",
        "in.gov.uidai.mAadhaarPlus",
        "com.google.android.apps.authenticator2",
        "com.azure.authenticator",
        "com.authy.authy",
        "com.x8bit.bitwarden",
        "com.onepassword.android",
        "com.agilebits.onepassword",
        "proton.android.pass",
        "keepass2android.keepass2android",
        // Global payments, banks & wallets
        "com.paypal.android.p2pmobile",
        "com.venmo",
        "com.squareup.cash",
        "com.zellepay.zelle",
        "com.google.android.apps.walletnfcrel", // Google Wallet
        "com.samsung.android.spay", // Samsung Wallet
        "com.revolut.revolut",
        "com.transferwise.android", // Wise
        "com.chase.sig.android",
        "com.infonow.bofa",
        "com.wf.wellsfargomobile",
        "com.citi.citimobile",
        "com.capitalone.mobilebanking",
        "com.coinbase.android",
        "com.binance.dev",
    )

    /** Package-name segments that mark banking, UPI, or security apps not in [KNOWN_PACKAGES]. */
    private val SEGMENT_KEYWORDS = listOf(
        "paytm",
        "phonepe",
        "paisa",
        "npci",
        "mobikwik",
        "freecharge",
        "payzapp",
        "netbanking",
        "mobanking",
        "imobile",
        "yono",
        "kotak",
        "hdfc",
        "icici",
        "idfc",
        "indusind",
        "authenticator",
        "digilocker",
        "aadhaar",
    )

    /**
     * System overlays/prompts (biometrics, permission dialogs, Play Services OTP/autofill sheets,
     * OEM security guards) that can briefly appear while a banking or UPI app is still active.
     * Seeing one of these must NOT be treated as leaving the banking app.
     */
    val TRANSIENT_SYSTEM_PACKAGES: Set<String> = setOf(
        "android",
        "com.android.systemui",
        "com.android.permissioncontroller",
        "com.google.android.permissioncontroller",
        "com.google.android.gms",
        "com.google.android.gsf",
        "com.samsung.android.biometrics.app.setting",
        "com.samsung.android.authfw",
        "com.samsung.android.samsungpass",
        "com.samsung.android.samsungpassautofill",
        "com.miui.securitycenter",
        "com.coloros.safecenter",
        "com.oplus.safecenter",
        "com.vivo.permissionmanager",
    )

    fun parsePackageList(raw: String?): Set<String> =
        raw.orEmpty()
            .split(',', '\n', ' ')
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .toSet()

    fun isTransientSystemPackage(packageName: CharSequence?, activeImePackage: String? = null): Boolean {
        val pkg = packageName?.toString()?.trim().orEmpty()
        if (pkg.isEmpty()) return true
        if (pkg == activeImePackage) return true
        if (pkg in TRANSIENT_SYSTEM_PACKAGES) return true
        val lower = pkg.lowercase()
        return lower.contains(".biometric") || lower.contains(".inputmethod") || lower.endsWith(".ime")
    }

    fun isSensitive(
        packageName: CharSequence?,
        ownPackage: String? = null,
        extraPackages: Set<String> = emptySet(),
        excludedPackages: Set<String> = emptySet(),
    ): Boolean {
        val pkg = packageName?.toString()?.trim().orEmpty()
        if (pkg.isEmpty() || pkg == ownPackage) return false
        if (pkg in excludedPackages) return false
        if (pkg in extraPackages) return true
        if (pkg in KNOWN_PACKAGES) return true
        val segments = pkg.lowercase().split('.')
        return segments.any { segment ->
            "bank" in segment ||
                segment.startsWith("upi") ||
                segment.endsWith("upi") ||
                SEGMENT_KEYWORDS.any { it in segment }
        }
    }
}

data class UsageEventRecord(
    val timestampMs: Long,
    val packageName: String,
    val eventType: Int,
)

/**
 * Pure state machine that decides when the user has genuinely left all sensitive apps so Hush can
 * safely re-enable its AccessibilityService.
 *
 * Uses Android's standard UsageEvents.Event integer constants directly so the state machine can be
 * thoroughly unit-tested on the JVM without Robolectric.
 */
class SensitiveAppExitTracker(
    initialSensitivePackage: String,
    private val ownPackage: String,
    private val extraPackages: Set<String> = emptySet(),
    private val excludedPackages: Set<String> = emptySet(),
    private val exitDebounceMs: Long = DEFAULT_EXIT_DEBOUNCE_MS,
) {
    var activeSensitivePackage: String = initialSensitivePackage
        private set
    private var activeSensitiveResumed: Boolean = true
    private var nonSensitivePackage: String? = null
    private var nonSensitiveSinceMs: Long? = null
    private var screenOffOrLocked: Boolean = false

    private var lastEventTimestampMs: Long = Long.MIN_VALUE
    private val seenAtLastTimestamp = HashSet<UsageEventRecord>()

    fun nextQueryStartMs(fallbackStartMs: Long): Long =
        if (lastEventTimestampMs == Long.MIN_VALUE) fallbackStartMs else lastEventTimestampMs

    fun onEvent(event: UsageEventRecord, activeImePackage: String? = null) {
        if (event.timestampMs < lastEventTimestampMs) return
        if (event.timestampMs == lastEventTimestampMs) {
            if (!seenAtLastTimestamp.add(event)) return
        } else {
            lastEventTimestampMs = event.timestampMs
            seenAtLastTimestamp.clear()
            seenAtLastTimestamp.add(event)
        }

        when (event.eventType) {
            EVENT_SCREEN_NON_INTERACTIVE, EVENT_KEYGUARD_SHOWN -> {
                screenOffOrLocked = true
                nonSensitiveSinceMs = null
            }
            EVENT_SCREEN_INTERACTIVE, EVENT_KEYGUARD_HIDDEN -> {
                screenOffOrLocked = false
                if (!activeSensitiveResumed && nonSensitivePackage != null && nonSensitiveSinceMs == null) {
                    nonSensitiveSinceMs = event.timestampMs
                }
            }
            EVENT_ACTIVITY_RESUMED -> {
                val pkg = event.packageName
                if (SensitiveApps.isTransientSystemPackage(pkg, activeImePackage)) return
                if (SensitiveApps.isSensitive(pkg, ownPackage, extraPackages, excludedPackages)) {
                    activeSensitivePackage = pkg
                    activeSensitiveResumed = true
                    nonSensitivePackage = null
                    nonSensitiveSinceMs = null
                } else {
                    activeSensitiveResumed = false
                    nonSensitivePackage = pkg
                    if (nonSensitiveSinceMs == null) {
                        nonSensitiveSinceMs = event.timestampMs
                    }
                }
            }
            EVENT_ACTIVITY_PAUSED, EVENT_ACTIVITY_STOPPED -> {
                if (event.packageName == activeSensitivePackage) {
                    activeSensitiveResumed = false
                }
            }
        }
    }

    fun onScreenOff() {
        screenOffOrLocked = true
        nonSensitiveSinceMs = null
    }

    fun onScreenUnlocked(nowMs: Long) {
        screenOffOrLocked = false
        if (!activeSensitiveResumed && nonSensitivePackage != null && nonSensitiveSinceMs == null) {
            nonSensitiveSinceMs = nowMs
        }
    }

    fun shouldResume(nowMs: Long, isScreenInteractive: Boolean, isKeyguardLocked: Boolean): Boolean {
        if (!isScreenInteractive || isKeyguardLocked || screenOffOrLocked) return false
        if (activeSensitiveResumed) return false
        val since = nonSensitiveSinceMs ?: return false
        if (nonSensitivePackage == ownPackage) return true
        return nowMs - since >= exitDebounceMs
    }

    companion object {
        const val DEFAULT_EXIT_DEBOUNCE_MS = 1_200L

        // Matches android.app.usage.UsageEvents.Event constants
        const val EVENT_ACTIVITY_RESUMED = 1 // MOVE_TO_FOREGROUND
        const val EVENT_ACTIVITY_PAUSED = 2 // MOVE_TO_BACKGROUND
        const val EVENT_SCREEN_INTERACTIVE = 15
        const val EVENT_SCREEN_NON_INTERACTIVE = 16
        const val EVENT_KEYGUARD_SHOWN = 17
        const val EVENT_KEYGUARD_HIDDEN = 18
        const val EVENT_ACTIVITY_STOPPED = 23
    }
}
