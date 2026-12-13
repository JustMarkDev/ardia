package com.ardia.android.reading

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.withLink
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import com.ardia.android.theme.MaterialType
import com.ardia.research.ResearchAnswer

fun citedText(text: String, citation: Color, onCite: ((Int) -> Unit)?): AnnotatedString = buildAnnotatedString {
    var cursor = 0
    for (run in ResearchAnswer.citationRuns(text)) {
        if (run.range.first > cursor) append(text.substring(cursor, run.range.first))
        cursor = run.range.last + 1
        if (onCite == null) continue
        for (number in run.numbers) {
            append(" ")
            val style = SpanStyle(color = citation, fontWeight = FontWeight.SemiBold, fontSize = 0.75.em, baselineShift = BaselineShift.Superscript)
            withLink(LinkAnnotation.Clickable("cite-$number", TextLinkStyles(style)) { onCite(number) }) {
                append(number.toString())
            }
        }
    }
    if (cursor < text.length) append(text.substring(cursor))
}

@Composable
fun AnswerBlocks(text: String, modifier: Modifier = Modifier, body: TextStyle = MaterialType.bodyLarge, onCite: ((Int) -> Unit)? = null) {
    val scheme = MaterialTheme.colorScheme
    val blocks = ResearchAnswer.blocks(text)
    SelectionContainer(modifier) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (block in blocks) {
                when (block) {
                    is ResearchAnswer.Block.Heading -> Text(
                        citedText(block.text, scheme.primary, onCite),
                        modifier = Modifier.padding(top = 4.dp).semantics { heading() },
                        style = MaterialType.titleMedium,
                        color = scheme.onSurface,
                    )
                    is ResearchAnswer.Block.Bullet -> Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text("•", style = body, color = scheme.onSurfaceVariant, modifier = Modifier.width(10.dp))
                        Text(citedText(block.text, scheme.primary, onCite), style = body, color = scheme.onSurface)
                    }
                    is ResearchAnswer.Block.Paragraph -> Text(citedText(block.text, scheme.primary, onCite), style = body, color = scheme.onSurface)
                }
            }
        }
    }
}
