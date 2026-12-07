package com.asterxsk.hush

import org.junit.Assert.*
import org.junit.Test

class TextInsertionTest {
    @Test fun insertsAtCursor() {
        assertEquals("hello new world" to 10, TextInsertion.splice("hello world", "new ", 6, 6))
    }

    @Test fun replacesReversedSelection() {
        assertEquals("aXd" to 2, TextInsertion.splice("abcd", "X", 3, 1))
    }

    @Test fun absentSelectionAppends() {
        assertEquals("hello!" to 6, TextInsertion.splice("hello", "!", -1, -1))
    }

    @Test fun clampsStaleSelection() {
        assertEquals("abc!" to 4, TextInsertion.splice("abc", "!", 20, 30))
    }

    @Test fun treatsShowingHintFlagAsEmpty() {
        assertEquals(
            "",
            TextInsertion.resolveExistingText(
                text = "Message",
                hintText = null,
                compatHintText = null,
                isShowingHintText = true,
                selectionStart = -1,
                selectionEnd = -1,
            ),
        )
    }

    @Test fun treatsDifferentCharSequenceHintMatchAsEmpty() {
        // StringBuilder("Message") != "Message" via CharSequence.equals, matching SpannableString vs String on Android
        val spannableLike: CharSequence = StringBuilder("Message")
        assertEquals(
            "",
            TextInsertion.resolveExistingText(
                text = spannableLike,
                hintText = "Message",
                compatHintText = null,
                isShowingHintText = false,
                selectionStart = -1,
                selectionEnd = -1,
            ),
        )
        assertEquals(
            "",
            TextInsertion.resolveExistingText(
                text = spannableLike,
                hintText = null,
                compatHintText = "Message",
                isShowingHintText = false,
                selectionStart = 0,
                selectionEnd = 0,
            ),
        )
    }

    @Test fun preservesLiteralMessageTypedByUser() {
        assertEquals(
            "Message",
            TextInsertion.resolveExistingText(
                text = "Message",
                hintText = "Message",
                compatHintText = null,
                isShowingHintText = false,
                selectionStart = 7,
                selectionEnd = 7,
            ),
        )
    }

    @Test fun prefersPasteWhenSelectionAbsentOnNonEmptyText() {
        assertTrue(
            TextInsertion.shouldPreferPaste(
                existingText = "Message",
                contentDescription = null,
                selectionStart = -1,
                selectionEnd = -1,
            ),
        )
    }

    @Test fun prefersPasteWhenMatchingContentDescriptionAtOrigin() {
        assertTrue(
            TextInsertion.shouldPreferPaste(
                existingText = "Message",
                contentDescription = "Message",
                selectionStart = 0,
                selectionEnd = 0,
            ),
        )
    }

    @Test fun doesNotPreferPasteForEmptyOrNormalTypedText() {
        assertFalse(TextInsertion.shouldPreferPaste("", "Message", -1, -1))
        assertFalse(TextInsertion.shouldPreferPaste("Hello ", "Message", 6, 6))
        assertFalse(TextInsertion.shouldPreferPaste("Message", "Message", 7, 7))
    }

    @Test fun springEnterOvershootsAndSettles() {
        val start = OverlaySpring.enter(0f)
        val peak = OverlaySpring.enter(0.31f)
        val end = OverlaySpring.enter(1f)
        assertEquals(0f, start.scale, 0.001f)
        assertTrue("Expected spring overshoot > 1.10, got ${peak.scale}", peak.scale > 1.10f)
        assertEquals(1f, end.scale, 0.001f)
        assertEquals(1f, end.alpha, 0.001f)
    }

    @Test fun springExitExpandsThenShrinksAndVanishes() {
        val start = OverlaySpring.exit(0f)
        val peak = OverlaySpring.exit(0.38f)
        val midShrink = OverlaySpring.exit(0.80f)
        val end = OverlaySpring.exit(1f)
        assertEquals(1f, start.scale, 0.001f)
        assertEquals(1f, start.alpha, 0.001f)
        assertTrue("Expected expand peak > 1.15, got ${peak.scale}", peak.scale > 1.15f)
        assertEquals(1f, peak.alpha, 0.001f)
        assertTrue("Expected shrink below 1.0, got ${midShrink.scale}", midShrink.scale < 1.0f)
        assertEquals(0f, end.scale, 0.001f)
        assertEquals(0f, end.alpha, 0.001f)
    }
}
