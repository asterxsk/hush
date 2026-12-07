package com.asterxsk.hush
import org.junit.Assert.*
import org.junit.Test
class TextInsertionTest {
    @Test fun insertsAtCursor() { assertEquals("hello new world" to 10,TextInsertion.splice("hello world","new ",6,6)) }
    @Test fun replacesReversedSelection() { assertEquals("aXd" to 2,TextInsertion.splice("abcd","X",3,1)) }
    @Test fun absentSelectionAppends() { assertEquals("hello!" to 6,TextInsertion.splice("hello","!",-1,-1)) }
    @Test fun clampsStaleSelection() { assertEquals("abc!" to 4,TextInsertion.splice("abc","!",20,30)) }
}
