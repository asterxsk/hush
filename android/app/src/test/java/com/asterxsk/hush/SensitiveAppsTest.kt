package com.asterxsk.hush

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SensitiveAppsTest {
    @Test
    fun matchesKnownPaymentApps() {
        assertTrue(SensitiveApps.isSensitive("money.super.payments"))
        assertTrue(SensitiveApps.isSensitive("com.google.android.apps.nbu.paisa.user"))
        assertTrue(SensitiveApps.isSensitive("com.phonepe.app"))
        assertTrue(SensitiveApps.isSensitive("net.one97.paytm"))
        assertTrue(SensitiveApps.isSensitive("in.org.npci.upiapp"))
    }

    @Test
    fun matchesBankAndUpiPackagesByName() {
        assertTrue(SensitiveApps.isSensitive("com.example.hdfcbank.mobile"))
        assertTrue(SensitiveApps.isSensitive("com.icici.bank.app"))
        assertTrue(SensitiveApps.isSensitive("com.somebank.upi"))
        assertTrue(SensitiveApps.isSensitive("in.example.upipay"))
    }

    @Test
    fun ignoresOrdinaryApps() {
        assertFalse(SensitiveApps.isSensitive("com.whatsapp"))
        assertFalse(SensitiveApps.isSensitive("com.android.chrome"))
        assertFalse(SensitiveApps.isSensitive("com.discord"))
        assertFalse(SensitiveApps.isSensitive("com.android.systemui"))
        assertFalse(SensitiveApps.isSensitive("com.example.cupid"))
        assertFalse(SensitiveApps.isSensitive(null))
        assertFalse(SensitiveApps.isSensitive(""))
    }

    @Test
    fun neverMatchesHushItself() {
        assertFalse(SensitiveApps.isSensitive("com.asterxsk.hush", ownPackage = "com.asterxsk.hush"))
    }
}
