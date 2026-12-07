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
}
