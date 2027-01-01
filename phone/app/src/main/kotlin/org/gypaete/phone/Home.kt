package org.gypaete.phone

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.gypaete.core.ComputerState
import org.gypaete.core.Now
import org.gypaete.core.Place
import org.gypaete.core.Project
import org.gypaete.core.SessionView
import org.gypaete.core.Wait

/** Long enough for it to be seen that something is tried. */
private const val TRIED_MS = 700L

/** What waits for the user first, then everything there is. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomePage(now: Now, open: (Shown) -> Unit, tryAgain: () -> Unit) {
    if (now.computers.isEmpty()) {
        Welcome { open(Shown.Pair) }
        return
    }
    val scope = rememberCoroutineScope()
    var isTrying by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        TopLine("Gypaete", null) { ComputersButton(now) { open(Shown.Computers) } }
        PullToRefreshBox(
            isRefreshing = isTrying,
            onRefresh = {
                isTrying = true
                scope.launch {
                    launch(Dispatchers.Default) { tryAgain() }
                    delay(TRIED_MS)
                    isTrying = false
                }
            },
        ) {
            LazyColumn(
                Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 18.dp, end = 18.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                waits(now, open)
                val severalComputers = now.computers.size > 1
                for (project in now.projects) project(project, severalComputers, open)
            }
        }
    }
}

private fun LazyListScope.waits(now: Now, open: (Shown) -> Unit) {
    if (now.waits.isEmpty()) {
        item("nothing") {
            val reaching = now.computers.all { it.state !is ComputerState.Connected }
            Dim(
                when {
                    now.computers.any { it.state == ComputerState.Reaching } && reaching ->
                        "Reaching your computers…"
                    reaching -> "No computer answers. Pull down to try again."
                    else -> "Nothing waits for you."
                },
                Modifier.padding(vertical = 10.dp),
            )
        }
        return
    }
    item("waits") { Section("Waits for you") }
    items(now.waits, key = ::keyOf) { wait ->
        WaitSlab(wait, now.computers.size > 1, Modifier.animateItem(), open)
    }
}

private fun keyOf(wait: Wait): String = when (wait) {
    is Wait.Question -> "question ${wait.question.id}"
    is Wait.Agent -> "agent ${wait.session.id}"
    is Wait.Ready -> "ready ${wait.ready.repository}/${wait.ready.worktree}"
}

@Composable
private fun WaitSlab(
    wait: Wait,
    severalComputers: Boolean,
    modifier: Modifier,
    open: (Shown) -> Unit,
) {
    fun where(place: String, computer: String) =
        listOf(place, if (severalComputers) computer else "").filter { it.isNotEmpty() }
            .joinToString(" · ")
    when (wait) {
        is Wait.Question -> {
            val question = wait.question
            Slab(
                modifier.alpha(if (question.reached) 1f else 0.6f),
                waits = true,
                onClick = { open(Shown.Ask(question.id.toLong())) },
            ) {
                Dim(where(question.place, question.computer), color = stone.goldText)
                Text(question.title, style = letters.strong, color = stone.text)
            }
        }
        is Wait.Agent -> {
            val session = wait.session
            Slab(
                modifier.alpha(if (session.reached) 1f else 0.6f),
                waits = true,
                onClick = { open(Shown.Session(session.id)) },
            ) {
                Dim(where(session.place, session.computer), color = stone.goldText)
                Text(
                    session.detail.ifEmpty { "An answer in its terminal" },
                    style = letters.strong,
                    color = stone.text,
                )
                Dim(session.title)
            }
        }
        is Wait.Ready -> {
            val ready = wait.ready
            Slab(
                modifier.alpha(if (ready.reached) 1f else 0.6f),
                onClick = { open(Shown.Ready(ready.repository, ready.worktree)) },
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    ReadyMark(side = 16.dp)
                    Dim(where(ready.place, ready.computer))
                }
                Text(
                    ready.summary.ifEmpty { "Its work is ready" },
                    style = letters.strong,
                    color = stone.text,
                )
                if (ready.review.isNotEmpty()) Dim(ready.review.replaceFirstChar(Char::uppercase))
            }
        }
    }
}

private fun LazyListScope.project(
    project: Project,
    severalComputers: Boolean,
    open: (Shown) -> Unit,
) {
    // What holds no session has nothing to open from here.
    val places = project.places.filter { it.sessions.isNotEmpty() }
    if (places.isEmpty()) return
    item("project ${project.name}") { Section(project.name) }
    items(places, key = { "place ${project.name}/${it.computer}/${it.name}" }) { place ->
        PlaceSlab(place, severalComputers, Modifier.animateItem(), open)
    }
}

@Composable
private fun PlaceSlab(
    place: Place,
    severalComputers: Boolean,
    modifier: Modifier,
    open: (Shown) -> Unit,
) {
    Slab(modifier.alpha(if (place.reached) 1f else 0.6f), padding = PaddingValues(6.dp)) {
        Row(
            Modifier.padding(start = 8.dp, end = 8.dp, top = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                place.name,
                Modifier.weight(1f),
                style = letters.small,
                color = stone.dim,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (severalComputers && place.name != place.computer) Dim(place.computer)
        }
        for (session in place.sessions) SessionLine(session) { open(Shown.Session(session.id)) }
    }
}

@Composable
private fun SessionLine(session: SessionView, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(Rounded)
            .clickable(onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        StateMark(session.mark)
        Column(Modifier.weight(1f)) {
            Text(
                session.title,
                style = letters.body,
                color = stone.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val said = session.detail.ifEmpty { inWords(session.mark) }
            if (said.isNotEmpty()) {
                Text(
                    said,
                    style = if (session.detail.isEmpty()) letters.oursSmall else letters.small,
                    color = colorOf(session.mark).takeIf { session.detail.isEmpty() } ?: stone.dim,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun ComputersButton(now: Now, onClick: () -> Unit) {
    val connected = now.computers.count { it.state is ComputerState.Connected }
    val words = when {
        now.computers.size == 1 -> now.computers[0].name
        else -> "$connected of ${now.computers.size}"
    }
    Row(
        Modifier
            .clip(Rounded)
            .clickable(onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Dot(connected == now.computers.size)
        Dim(words)
    }
}

@Composable
private fun Welcome(pair: () -> Unit) {
    Column(
        Modifier.fillMaxSize().safeDrawingPadding().padding(28.dp),
        verticalArrangement = Arrangement.spacedBy(18.dp, Alignment.CenterVertically),
    ) {
        Text("Gypaete", style = letters.page, color = stone.title)
        Text(
            "Your agents, when you are away from your computer: what they ask, what they do, " +
                "and a word to them.",
            style = letters.body,
            color = stone.text,
        )
        Dim(
            "On the computer, open Computers and choose “Pair a phone”, or type " +
                "gypaete pair --phone in a terminal.",
        )
        Press("Pair a computer", Modifier.fillMaxWidth(), Kind.Main, onClick = pair)
        Box(Modifier.size(24.dp))
    }
}
