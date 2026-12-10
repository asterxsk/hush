package com.asterxsk.hush

/**
 * Banking, UPI, wallet and payment apps. Many of these refuse to work (or block payments) while
 * any third-party accessibility service is turned on, so Hush turns its own accessibility service
 * off when one of them comes to the foreground.
 */
object SensitiveApps {
    /** Known package names. Matching is exact. */
    val KNOWN_PACKAGES: Set<String> = setOf(
        // UPI apps and wallets (India)
        "money.super.payments", // super.money
        "com.google.android.apps.nbu.paisa.user", // Google Pay
        "com.phonepe.app",
        "net.one97.paytm",
        "in.org.npci.upiapp", // BHIM
        "com.dreamplug.androidapp", // CRED
        "com.mobikwik_new",
        "com.freecharge.android",
        "com.enstage.wibmo.hdfc", // PayZapp
        "com.naviapp", // Navi
        "com.fampay.in",
        "com.bharatpe.app",
        "indwin.c3.shareapp", // slice
        "com.myairtelapp", // Airtel Thanks / Payments Bank
        "com.sbi.upi", // BHIM SBI Pay
        // Banks (India)
        "com.sbi.lotusintouch", // YONO SBI
        "com.sbi.SBIFreedomPlus",
        "com.snapwork.hdfc",
        "com.csam.icici.bank.imobile",
        "com.axis.mobile",
        "com.msf.kbank.mobile", // Kotak
        "com.bankofbaroda.mconnect",
        "com.canarabank.mobility",
        "com.idfcfirstbank.optimus",
        "com.unionbank.ecommerce.mobile.android",
        // Global payments and wallets
        "com.paypal.android.p2pmobile",
        "com.venmo",
        "com.squareup.cash",
        "com.zellepay.zelle",
        "com.google.android.apps.walletnfcrel", // Google Wallet
        "com.samsung.android.spay", // Samsung Wallet
        "com.revolut.revolut",
        "com.transferwise.android", // Wise
    )

    /** Package-name segments that mark payment apps even when they are not in the list. */
    private val SEGMENT_KEYWORDS = listOf("paytm", "phonepe", "paisa", "npci", "mobikwik", "freecharge", "payzapp")

    fun isSensitive(packageName: CharSequence?, ownPackage: String? = null): Boolean {
        val pkg = packageName?.toString()?.trim().orEmpty()
        if (pkg.isEmpty() || pkg == ownPackage) return false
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
