package com.ardia.android.reading

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.android.theme.MaterialType
import com.ardia.android.ui.Bar
import com.ardia.android.ui.BarIconButton
import com.ardia.android.ui.Monogram
import com.ardia.android.ui.Symbol
import com.ardia.design.ArdiaSymbols
import com.ardia.research.ResearchAnswer

@Composable
fun BrowseForMeScreen(session: BrowseForMe, reading: Reading) {
    val scheme = MaterialTheme.colorScheme
    val context = LocalContext.current
    val phase = session.phase
    val talk by reading.talk.collectAsState()
    val speaking = talk?.talk
    if (speaking != null) WatchesTalkToMe(session, speaking)
    val barRoom = if (speaking != null && listenBarShown(session, speaking)) ListenBarLayout.room else 0.dp
    BackHandler { reading.closeResearch() }
    Box(Modifier.fillMaxSize().background(scheme.surface)) {
        Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.statusBars)) {
            Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                BarIconButton(ArdiaSymbols.xmark, "Close Browse for Me", reading::closeResearch, tint = scheme.onSurface)
                Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Symbol(ArdiaSymbols.sparkles, size = 20.dp, tint = scheme.primary)
                    Text(if (session.isPrivate) "Browse for Me · Incognito" else "Browse for Me", style = MaterialType.titleMedium, color = scheme.onSurface, maxLines = 1)
                }
                if (session.isFinished && session.answer.isNotBlank()) {
                    BarIconButton(ArdiaSymbols.docOnDoc, "Copy Answer", { copyText(context, "Answer", session.shareText()) })
                    BarIconButton(ArdiaSymbols.squareAndArrowUp, "Share Answer", { shareText(context, session.shareText(), session.query) })
                }
            }
            Column(
                Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .verticalScroll(rememberScrollState())
                    .windowInsetsPadding(WindowInsets.navigationBars)
                    .padding(horizontal = 24.dp)
                    .padding(bottom = 24.dp + barRoom),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Text(session.query, modifier = Modifier.semantics { heading() }, style = MaterialType.headlineSmall, color = scheme.onSurface)
                if (session.sources.isNotEmpty() || session.links.isNotEmpty()) Sources(session, reading)
                Column(Modifier.semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    when (phase) {
                        BrowseForMe.Phase.Searching -> Working("Searching the web…")
                        is BrowseForMe.Phase.Reading -> Working(if (phase.total == 0) "Reading pages…" else "Reading pages · ${phase.done} of ${phase.total}")
                        BrowseForMe.Phase.Writing -> {
                            if (session.answer.isBlank()) Working(if (session.usesCloud) "Writing with ChatGPT…" else "Writing on this phone…") else Answer(session, reading)
                            TextButton(onClick = session::stopEarly) { Text("Stop") }
                        }
                        BrowseForMe.Phase.Done -> Answer(session, reading)
                        is BrowseForMe.Phase.NeedsChatGPT -> {
                            Text("This phone can’t write answers yet.", style = MaterialType.titleMedium, color = scheme.onSurface)
                            Text(listOfNotNull(phase.note, "Browse for Me writes with Gemini Nano on phones that have it, or with your ChatGPT plan once it’s connected.").joinToString(" "), style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant)
                            ConnectChatGPTButton(session, reading)
                            FilledTonalButton(onClick = session::retry) { Text("Try Again") }
                        }
                        is BrowseForMe.Phase.Failed -> {
                            Text(phase.message, style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                            FilledTonalButton(onClick = session::retry) { Text("Try Again") }
                        }
                    }
                }
                if (session.canUseChatGPTOnPrivate) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        TextButton(onClick = session::useChatGPTOnPrivate) { Text("Use ChatGPT") }
                        Text("This search stayed on your phone because it’s Incognito. Use ChatGPT sends the pages’ text and your question to ChatGPT on your plan.", style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
                    }
                }
            }
        }
        if (speaking != null) {
            ListenBar(
                session,
                speaking,
                Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.navigationBars).padding(horizontal = 16.dp).padding(bottom = 8.dp),
            )
        }
    }
}

@Composable
private fun ConnectChatGPTButton(session: BrowseForMe, reading: Reading) {
    val account = reading.chatGPT ?: return
    val state by account.state.collectAsState()
    if (state.isConnected) return
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    FilledTonalButton(
        enabled = !state.isSigningIn,
        onClick = {
            val activity = context.findActivity() ?: return@FilledTonalButton
            reading.connectChatGPT(activity) { connected -> if (connected && !session.isPrivate) session.rewrite() }
        },
    ) { Text(if (state.isSigningIn) "Waiting for ChatGPT…" else "Continue with ChatGPT") }
    state.problem?.let { Text(it, style = MaterialType.bodySmall, color = scheme.error) }
    Text(ChatGPTCopy.NEEDS_PLAN, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
}

@Composable
private fun Answer(session: BrowseForMe, reading: Reading) {
    val scheme = MaterialTheme.colorScheme
    AnswerBlocks(session.answer, onCite = { number -> session.source(number)?.let { reading.openCited(session, it.url) } })
    if (session.isFinished) {
        val by = when (session.writer) {
            BrowseForMe.Writer.ChatGPT -> "Written by ChatGPT on your plan from these pages."
            BrowseForMe.Writer.OnDevice -> "Written on this phone by ${reading.model.name}. Check the pages for anything important."
            BrowseForMe.Writer.Excerpts -> "Quoted from these pages, nothing rewritten."
            null -> null
        }
        val stopped = if (session.stoppedEarly) "You stopped this answer early." else null
        listOfNotNull(session.note, by, stopped).distinct().forEach { Text(it, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant) }
    }
}

@Composable
private fun Sources(session: BrowseForMe, reading: Reading) {
    val scheme = MaterialTheme.colorScheme
    val cited = ResearchAnswer.citations(session.answer).toSet()
    val chips = if (session.sources.isNotEmpty()) {
        session.sources.map { Triple<Int?, String, String>(it.id, it.url, it.siteName.ifBlank { it.title }) }
    } else {
        session.links.map { Triple<Int?, String, String>(null, it.url, it.host) }
    }
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for ((number, url, site) in chips) {
            val highlighted = number != null && number in cited
            Row(
                Modifier
                    .clip(RoundedCornerShape(18.dp))
                    .background(if (highlighted) scheme.secondaryContainer else scheme.surfaceContainerHigh)
                    .clickable(enabled = number != null) { reading.openCited(session, url) }
                    .heightIn(min = 36.dp)
                    .widthIn(max = 220.dp)
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Monogram(url, 18.dp)
                Text(
                    if (number != null) "$number  $site" else site,
                    style = MaterialType.labelLarge,
                    color = if (highlighted) scheme.onSecondaryContainer else scheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}
