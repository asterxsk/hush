package com.asterxsk.hush

import org.junit.Assert.*
import org.junit.Test

class DefaultsAndHistoryTest {
    @Test fun defaultsUnloadImmediatelyAndKeepFiveHistoryEntries() {
        assertEquals(0, HushSettings.DEFAULT_UNLOAD_MINUTES)
        assertEquals(5, HushSettings.DEFAULT_HISTORY_LIMIT)
    }

    @Test fun trimHistoryKeepsFiveUnstarredAndPreservesStarred() {
        val entries = listOf(
            HistoryEntry("1", "one", 1, 1000, "m", "en", starred = false),
            HistoryEntry("2", "two", 2, 1000, "m", "en", starred = true),
            HistoryEntry("3", "three", 3, 1000, "m", "en", starred = false),
            HistoryEntry("4", "four", 4, 1000, "m", "en", starred = false),
            HistoryEntry("5", "five", 5, 1000, "m", "en", starred = false),
            HistoryEntry("6", "six", 6, 1000, "m", "en", starred = false),
            HistoryEntry("7", "seven", 7, 1000, "m", "en", starred = true),
            HistoryEntry("8", "eight", 8, 1000, "m", "en", starred = false),
        )
        val trimmed = trimHistory(entries, HushSettings.DEFAULT_HISTORY_LIMIT)
        assertEquals(listOf("1", "2", "3", "4", "5", "6", "7"), trimmed.map { it.id })
    }

    @Test fun errorAutoDismissDurationAndIdleStageResolution() {
        assertEquals(5_000L, HushEngineController.ERROR_AUTO_DISMISS_MS)
        assertEquals("No Model", resolveIdleStage(hasModels = false, hasLoadedModel = false))
        assertEquals("Standby", resolveIdleStage(hasModels = true, hasLoadedModel = false))
        assertEquals("Ready", resolveIdleStage(hasModels = true, hasLoadedModel = true))
    }

    @Test fun apiKeyMaskingAndRawTextJsonRoundTrip() {
        assertEquals("gsk_••••cdef", HushSecureStore.maskApiKey("gsk_1234567890abcdef"))
        assertEquals("••••••••", HushSecureStore.maskApiKey("tiny"))
        val entry = HistoryEntry("1", "Meet on Wednesday at 5.", 1, 1000, "m", "en", rawText = "um meet at Tuesday no sorry Wednesday at five")
        val json = entry.json()
        assertEquals("Meet on Wednesday at 5.", json.getString("text"))
        assertEquals("um meet at Tuesday no sorry Wednesday at five", json.getString("raw_text"))
    }
}
