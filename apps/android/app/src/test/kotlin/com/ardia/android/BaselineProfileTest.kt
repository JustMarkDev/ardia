package com.ardia.android

import java.io.File
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BaselineProfileTest {
    @Test
    fun baselineProfileClassRulesCarryNoFlags() {
        val rules = File("src/main/baseline-prof.txt").readLines().map { it.trim() }.filter { it.isNotEmpty() }
        assertTrue(rules.isNotEmpty())
        val invalid = rules.filter { !it.contains("->") && !it.startsWith("L") }
        assertFalse("Class rules cannot carry flags: $invalid", invalid.isNotEmpty())
    }
}
