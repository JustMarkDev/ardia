package com.ardia.android.reading

import com.ardia.browser.ReadableContent
import com.ardia.research.ResearchDigest
import com.ardia.research.ResearchSource
import java.text.BreakIterator
import java.util.Locale

object Sentences {
    fun of(paragraphs: Iterable<String>, locale: Locale = Locale.getDefault()): List<String> {
        val result = mutableListOf<String>()
        val iterator = BreakIterator.getSentenceInstance(locale)
        for (paragraph in paragraphs) {
            iterator.setText(paragraph)
            var start = iterator.first()
            var end = iterator.next()
            while (end != BreakIterator.DONE) {
                val sentence = paragraph.substring(start, end).trim()
                if (sentence.isNotEmpty()) result += sentence
                start = end
                end = iterator.next()
            }
        }
        return result
    }
}

object PageExcerpts {
    const val LINE_LIMIT = 4
    const val SHORTEST_LINE = 40
    const val LONGEST_LINE = 320

    fun lines(content: ReadableContent): String {
        val lines = mutableListOf<String>()
        val seen = mutableSetOf<String>()
        fun add(sentence: String) {
            val text = sentence.trim()
            if (text.length !in SHORTEST_LINE..LONGEST_LINE || lines.size >= LINE_LIMIT) return
            if (!seen.add(text.lowercase(Locale.ROOT).take(60))) return
            lines += "- $text"
        }
        content.excerpt?.let { add(it) }
        for (paragraph in content.paragraphs.take(40)) {
            if (lines.size >= LINE_LIMIT) break
            Sentences.of(listOf(paragraph)).firstOrNull()?.let { add(it) }
        }
        if (lines.isEmpty()) {
            content.paragraphs.firstOrNull { it.trim().length >= SHORTEST_LINE }?.let { lines += "- " + ResearchDigest.clipped(it.trim(), LONGEST_LINE) }
        }
        return lines.joinToString("\n")
    }
}

object ResearchExcerpts {
    const val LINE_LIMIT = 5
    const val SHORTEST_LINE = 40
    const val LONGEST_LINE = 320

    fun answer(query: String, sources: List<ResearchSource>): String {
        val terms = ResearchDigest.terms(query)
        val lines = mutableListOf<String>()
        val seen = mutableSetOf<String>()
        for (source in sources) {
            if (lines.size >= LINE_LIMIT) break
            val sentence = bestSentence(source.paragraphs, terms) ?: continue
            if (!seen.add(sentence.lowercase(Locale.ROOT).take(60))) continue
            lines += "- $sentence [${source.id}]"
        }
        return lines.joinToString("\n")
    }

    fun bestSentence(paragraphs: List<String>, terms: Set<String>): String? {
        var best: String? = null
        var bestScore = Int.MIN_VALUE
        Sentences.of(paragraphs.take(60)).forEachIndexed { index, sentence ->
            val text = sentence.trim()
            if (text.length !in SHORTEST_LINE..LONGEST_LINE || text.contains('[')) return@forEachIndexed
            val score = ResearchDigest.score(text, terms) * 4 - index / 8
            if (score > bestScore) {
                best = text
                bestScore = score
            }
        }
        return best
    }
}
