package com.ardia.android.reading

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.ardia.android.theme.MaterialType
import com.ardia.android.ui.Symbol
import com.ardia.design.ArdiaSymbols
import com.ardia.research.EarListening
import com.ardia.research.ListeningOutput
import com.ardia.talk.TalkToMe
import com.ardia.talk.TalkToMeVoice

object ListenBarLayout {
    val room = 72.dp
}

@Composable
fun WatchesTalkToMe(session: BrowseForMe, talk: TalkToMe) {
    val settings by talk.settings.collectAsState()
    val ready = settings.download is TalkToMeVoice.State.Ready
    LaunchedEffect(session.id, session.phase, session.answer, settings.on, ready) {
        talk.watch(session.id, session.phase == BrowseForMe.Phase.Done, session.answer)
    }
}

@Composable
fun listenBarShown(session: BrowseForMe, talk: TalkToMe): Boolean {
    val bar by talk.bar.collectAsState()
    return bar.shown && bar.session == session.id
}

@Composable
fun ListenBar(session: BrowseForMe, talk: TalkToMe, modifier: Modifier = Modifier) {
    val bar by talk.bar.collectAsState()
    if (!bar.shown || bar.session != session.id) return
    val scheme = MaterialTheme.colorScheme
    val state = bar.state
    val output = (state as? EarListening.State.Playing)?.output ?: (state as? EarListening.State.Paused)?.output
    val aloud = state == EarListening.State.Playing(ListeningOutput.Speaker)
    val fraction by animateFloatAsState(bar.fraction.toFloat().coerceIn(0f, 1f), tween(250, easing = LinearEasing), label = "listened")
    val shape = RoundedCornerShape(28.dp)
    Box(modifier.fillMaxWidth().widthIn(max = 680.dp).clip(shape).background(scheme.surfaceContainerHigh, shape)) {
        Box(Modifier.matchParentSize()) {
            Box(Modifier.fillMaxHeight().fillMaxWidth(fraction).background(scheme.primary.copy(alpha = 0.18f)))
        }
        Row(
            Modifier.fillMaxWidth().padding(start = 20.dp, end = 4.dp).padding(vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Symbol(if (output == ListeningOutput.Earpiece) ArdiaSymbols.earFill else ArdiaSymbols.ear, size = 24.dp, tint = scheme.onSurface)
            Text(
                TalkToMe.line(state),
                style = MaterialType.titleSmall,
                color = scheme.onSurface,
                maxLines = 2,
                modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
            )
            Box(
                Modifier
                    .size(48.dp)
                    .clip(CircleShape)
                    .clickable { talk.toggleSpeaker(session.id) }
                    .semantics {
                        role = Role.Button
                        contentDescription = if (aloud) "Pause" else "Play Out Loud"
                    },
                contentAlignment = Alignment.Center,
            ) {
                if (bar.preparing) {
                    CircularProgressIndicator(Modifier.size(20.dp), color = scheme.onSurfaceVariant, strokeWidth = 2.dp)
                } else {
                    Symbol(if (aloud) ArdiaSymbols.pauseFill else ArdiaSymbols.speakerWave2Fill, size = 22.dp, tint = scheme.primary)
                }
            }
        }
    }
}
