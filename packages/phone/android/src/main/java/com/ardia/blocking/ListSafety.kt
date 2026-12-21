package com.ardia.blocking

data class ListBudget(
    val maxRulesPerList: Int = 250_000,
    val maxCharsPerList: Long = 16_000_000,
    val maxRulesTotal: Int = 500_000,
    val maxCharsTotal: Long = 40_000_000,
)

class FilterListTooLargeException(val listId: String) : Exception("filter list $listId is over its budget")

internal object ListRegex {
    const val MAX_SOURCE_LENGTH = 8_192
    const val MAX_PROGRAM_SIZE = 4_096
    const val MAX_INPUT_LENGTH = 8_192
    const val BASE_STEPS = 500_000
    const val STEPS_PER_CHARACTER = 256

    const val STEPS_PER_RULE_CHECK = 64
    const val MAX_UNINDEXED_PER_LIST = 128
    const val MAX_UNINDEXED_TOTAL = 256

    fun isUnindexed(filter: NetworkFilter): Boolean =
        filter.isRegex && filter.includeDomains.isEmpty() && Tokens.regexCandidates(filter.pattern).isEmpty()

    fun stepsFor(length: Int): Int = BASE_STEPS + STEPS_PER_CHARACTER * minOf(length, MAX_INPUT_LENGTH)
    const val MAX_TREE_DEPTH = 1_536L
    const val MAX_EXPANSION = 16_384L
    const val MAX_UNICODE_ESCAPES = 16
    const val MAX_CHAR_CLASSES = 256
    const val MAX_CLASS_ITEMS_PER_CLASS = 128
    const val MAX_CLASS_ITEMS_TOTAL = 2_048
    private const val CHECK_VERSION = 3L
    val POLICY: Int = listOf(
        CHECK_VERSION,
        MAX_SOURCE_LENGTH.toLong(),
        MAX_PROGRAM_SIZE.toLong(),
        MAX_TREE_DEPTH,
        MAX_EXPANSION,
        MAX_UNICODE_ESCAPES.toLong(),
        MAX_CHAR_CLASSES.toLong(),
        MAX_CLASS_ITEMS_PER_CLASS.toLong(),
        MAX_CLASS_ITEMS_TOTAL.toLong(),
    ).hashCode()
    private val budgetSkips = java.util.concurrent.atomic.AtomicLong()

    val rulesSkippedForBudget: Long get() = budgetSkips.get()

    internal fun countBudgetSkip() {
        budgetSkips.incrementAndGet()
    }

    sealed interface Checked {
        class Ready(val program: com.google.re2j.ArdiaProgramBridge.Program) : Checked

        data object Unsupported : Checked

        data object OverBudget : Checked
    }

    fun compile(source: String, matchCase: Boolean): com.google.re2j.Pattern? {
        if (check(source, matchCase) !is Checked.Ready) return null
        val expression = withoutCaptures(source)
        return com.google.re2j.Pattern.compile(expression, if (matchCase) 0 else com.google.re2j.Pattern.CASE_INSENSITIVE)
    }

    fun check(source: String, matchCase: Boolean): Checked {
        if (source.isEmpty() || source.length > MAX_SOURCE_LENGTH || usesQuoting(source)) return Checked.Unsupported
        if (exceedsParseBudget(source)) return Checked.OverBudget
        val expression = withoutCaptures(source)
        return try {
            val parsed = com.google.re2j.ArdiaRegexCosts.parse(if (matchCase) expression else "(?i)$expression") ?: return Checked.Unsupported
            val cost = com.google.re2j.ArdiaRegexCosts.of(parsed)
            if (cost.depth > MAX_TREE_DEPTH || cost.expansion > MAX_EXPANSION) return Checked.OverBudget
            val program = com.google.re2j.ArdiaProgramBridge.compile(parsed, MAX_PROGRAM_SIZE) ?: return Checked.Unsupported
            Checked.Ready(program)
        } catch (error: com.google.re2j.PatternSyntaxException) {
            Checked.Unsupported
        } catch (error: RuntimeException) {
            Checked.Unsupported
        } catch (overflow: StackOverflowError) {
            Checked.OverBudget
        }
    }

    internal fun exceedsParseBudget(source: String): Boolean {
        var unicodeEscapes = 0
        var charClasses = 0
        var totalClassItems = 0
        var index = 0
        while (index < source.length) {
            when (source[index]) {
                '\\' -> {
                    if (index + 1 < source.length) {
                        when (source[index + 1]) {
                            'p', 'P' -> {
                                if (++unicodeEscapes > MAX_UNICODE_ESCAPES) return true
                                if (++charClasses > MAX_CHAR_CLASSES) return true
                            }
                            'd', 'D', 'w', 'W', 's', 'S' -> {
                                if (++charClasses > MAX_CHAR_CLASSES) return true
                            }
                        }
                        index += 2
                    } else {
                        index++
                    }
                }
                '[' -> {
                    if (++charClasses > MAX_CHAR_CLASSES) return true
                    val end = classEnd(source, index).let { if (it < 0) source.length else it }
                    var cursor = index + 1
                    if (cursor < end && source[cursor] == '^') cursor++
                    var items = 0
                    if (cursor < end && source[cursor] == ']') {
                        cursor++
                        items++
                    }
                    while (cursor < end) {
                        when {
                            source[cursor] == '\\' && cursor + 1 < end -> {
                                val next = source[cursor + 1]
                                if (next == 'p' || next == 'P') {
                                    if (++unicodeEscapes > MAX_UNICODE_ESCAPES) return true
                                    cursor += 2
                                    if (cursor < end && source[cursor] == '{') {
                                        val close = source.indexOf('}', cursor + 1)
                                        if (close in 0 until end) cursor = close + 1
                                    } else if (cursor < end) {
                                        cursor++
                                    }
                                } else if (next == 'x' && cursor + 2 < end && source[cursor + 2] == '{') {
                                    val close = source.indexOf('}', cursor + 3)
                                    cursor = if (close in 0 until end) close + 1 else cursor + 2
                                } else {
                                    cursor += 2
                                }
                                items++
                            }
                            source.startsWith("[:", cursor) -> {
                                val close = source.indexOf(":]", cursor + 2)
                                cursor = if (close in 0 until end) close + 2 else cursor + 1
                                items++
                            }
                            else -> {
                                cursor++
                                items++
                            }
                        }
                        if (items > MAX_CLASS_ITEMS_PER_CLASS || totalClassItems + items > MAX_CLASS_ITEMS_TOTAL) return true
                    }
                    totalClassItems += items
                    index = end + 1
                }
                else -> index++
            }
        }
        return false
    }

    internal fun usesQuoting(source: String): Boolean {
        var index = 0
        while (index < source.length - 1) {
            if (source[index] == '\\') {
                if (source[index + 1] == 'Q' || source[index + 1] == 'E') return true
                index += 2
            } else {
                index++
            }
        }
        return false
    }

    internal fun classEnd(source: String, open: Int, to: Int = source.length): Int {
        var index = open + 1
        if (index < to && source[index] == '^') index++
        if (index < to && source[index] == ']') index++
        while (index < to) {
            when {
                source[index] == '\\' -> index += 2
                source.startsWith("[:", index) -> {
                    val close = source.indexOf(":]", index + 2)
                    index = if (close in 0 until to) close + 2 else index + 1
                }
                source[index] == ']' -> return index
                else -> index++
            }
        }
        return -1
    }

    internal fun dependsOnInputEnd(source: String): Boolean {
        var index = 0
        while (index < source.length) {
            when (source[index]) {
                '\\' -> {
                    if (index + 1 < source.length && source[index + 1] in "zbB") return true
                    index++
                }
                '[' -> {
                    val end = classEnd(source, index)
                    if (end < 0) return true
                    index = end
                }
                '$' -> return true
            }
            index++
        }
        return false
    }

    internal fun withoutCaptures(source: String): String {
        val out = StringBuilder(source.length + 16)
        var index = 0
        while (index < source.length) {
            val char = source[index]
            when {
                char == '\\' && index + 1 < source.length -> {
                    out.append(char).append(source[index + 1])
                    index += 2
                    continue
                }
                char == '[' -> {
                    val end = classEnd(source, index).let { if (it < 0) source.length - 1 else it }
                    out.append(source, index, end + 1)
                    index = end + 1
                    continue
                }
                char == '(' && !source.startsWith("(?", index) -> {
                    out.append("(?:")
                    index++
                    continue
                }
                char == '(' && (source.startsWith("(?P<", index) || (source.startsWith("(?<", index) && index + 3 < source.length && source[index + 3].isLetter())) -> {
                    val close = source.indexOf('>', index)
                    if (close > 0) {
                        out.append("(?:")
                        index = close + 1
                        continue
                    }
                }
            }
            out.append(char)
            index++
        }
        return out.toString()
    }
}
