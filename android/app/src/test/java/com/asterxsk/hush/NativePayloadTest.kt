package com.asterxsk.hush

import org.junit.Assert.*
import org.junit.Test

class NativePayloadTest {
    @Test fun readyStateAllowsNullError() {
        assertEquals("ready",NativePayload.parse("""{"status":"ready","error":null}""").getString("status"))
    }
    @Test fun transcriptPreservesNativeTrailingSpace() {
        assertEquals("Hello. ",NativePayload.parse("""{"ok":true,"raw_text":"hello","cleaned_text":"Hello. "}""").getString("cleaned_text"))
    }
    @Test fun exposesNativeFailure() {
        val failure=runCatching { NativePayload.parse("""{"ok":false,"cancelled":false,"error":"Model missing"}""") }.exceptionOrNull()
        assertEquals("Model missing",failure?.message)
    }
    @Test fun rejectsMalformedResponse() {
        assertTrue(runCatching { NativePayload.parse("not json") }.isFailure)
    }
    @Test fun rejectsStateFailureWithoutMessage() {
        assertTrue(runCatching { NativePayload.parse("""{"status":"error","error":null}""") }.isFailure)
    }
}
