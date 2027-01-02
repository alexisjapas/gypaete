package org.gypaete.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.ScrollableState
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import org.gypaete.core.AskedStepView
import org.gypaete.core.AskedView
import org.gypaete.core.AskedWhat
import org.gypaete.core.Background
import org.gypaete.core.Chosen
import org.gypaete.core.Ending
import org.gypaete.core.LineKind
import org.gypaete.core.Mark
import org.gypaete.core.Phone
import org.gypaete.core.SessionView
import org.gypaete.core.StepMark
import org.gypaete.core.StepView
import org.gypaete.core.TalkLine
import org.gypaete.core.TalkRow
import org.gypaete.core.Talked
import org.gypaete.core.Unread
import org.gypaete.core.timeInWords

private const val SECOND_MS = 1000L

/** How long what is asked is there before it can be answered: a finger that
 * was on its way to something else does not allow it. */
private const val SETTLED_MS = 600L

/** How many lines of what a step gave or changed are in the thread. */
private const val LINES_SHOWN = 12

/** How far "Read on" goes: less than what is seen on any phone. */
private val PAGE_READ = 400.dp

/** How many lines of what is asked are laid out in the thread, at most. */
private const val LINES_ASKED = 60

/** Something to read by itself, over the conversation. */
private sealed interface Reading {
    /** All that the agent asks to do, and the answer to it. */
    data class Asked(val id: String) : Reading

    data class Step(val title: String, val step: StepView) : Reading
}

/** The conversation of an agent, what it asks, and a word to it. */
@Composable
fun TalkPage(
    gypaete: Gypaete,
    phone: Phone,
    id: String,
    title: String,
    session: SessionView?,
    back: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val talk = remember(id) { TalkState(scope, gypaete.scope) }
    LaunchedEffect(id) { talk.show(phone, id) }
    // What is being written is there again when the screen is turned.
    var kept by rememberSaveable(id) { mutableStateOf("") }
    LaunchedEffect(talk) { if (talk.written.isEmpty()) talk.written = kept }
    LaunchedEffect(talk.written) { kept = talk.written }
    var reading by remember { mutableStateOf<Reading?>(null) }
    val now = talk.now
    val asked = now?.asked
    // It was answered, here or on a computer.
    (reading as? Reading.Asked)?.let { if (asked?.id != it.id) reading = null }

    when (val read = reading) {
        is Reading.Asked -> if (asked != null) {
            BackHandler { reading = null }
            AskedPage(talk, asked) { reading = null }
            return
        }
        is Reading.Step -> {
            BackHandler { reading = null }
            StepPage(talk, read.title, read.step) { reading = null }
            return
        }
        null -> {}
    }

    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        TopLine(title, back) { if (session != null) StateOf(session) }
        Thread(talk, now, session, Modifier.weight(1f)) { reading = it }
        Column(
            Modifier.padding(start = 12.dp, end = 12.dp, top = 6.dp, bottom = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (talk.said.isNotEmpty()) Dim(talk.said)
            now?.background?.forEach { task -> InBackground(talk, task) }
            now?.unread?.forEach { said -> NotRead(talk, said, now.since > 0uL) }
            if (asked != null) {
                key(asked.id) {
                    Asked(talk, asked, now.asks.toInt()) { reading = Reading.Asked(asked.id) }
                }
            }
            talk.trouble?.let { Dim(it, color = stone.failed) }
            WriteLine(talk, now, session)
        }
    }
}

// -------------------------------------------------------------------- Thread

@Composable
private fun Thread(
    talk: TalkState,
    now: Talked?,
    session: SessionView?,
    modifier: Modifier,
    read: (Reading) -> Unit,
) {
    val list = rememberLazyListState()
    val rows = talk.rows
    val goesOn = now != null && now.since > 0uL
    // What was folded or unfolded by hand, and the steps that are opened.
    val folds = remember { mutableStateMapOf<ULong, Boolean>() }
    val opened = remember { mutableStateMapOf<ULong, Boolean>() }
    LaunchedEffect(talk.sent) { if (talk.sent > 0) list.scrollToItem(0) }
    // What is unfolded opens under the finger: the list, which is laid out from
    // its end, is moved by what it grew.
    var touched by remember { mutableStateOf<ULong?>(null) }
    val heights = remember { HashMap<ULong, Int>() }
    val scope = rememberCoroutineScope()
    // From the bottom: what is said last stays in sight while it is written,
    // and what is read above stays where it is.
    LazyColumn(
        modifier.fillMaxWidth(),
        state = list,
        reverseLayout = true,
        contentPadding = PaddingValues(horizontal = 18.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp, Alignment.Bottom),
    ) {
        item("now") { AtTheEnd(now, rows.isEmpty(), session) }
        items(rows.size, key = { keyOf(rows[rows.lastIndex - it]) }) { fromEnd ->
            when (val row = rows[rows.lastIndex - fromEnd]) {
                is TalkRow.Said -> Said(row)
                is TalkRow.Words -> SelectionContainer { Prose(row.text, Modifier.fillMaxWidth()) }
                is TalkRow.Steps -> Steps(
                    row,
                    isWhole = folds[row.id] ?: false,
                    goesOn = goesOn && (fromEnd == 0 || row.underWay),
                    opened,
                    Modifier.onSizeChanged { size ->
                        val grew = size.height - (heights.put(row.id, size.height) ?: size.height)
                        if (touched == row.id && grew != 0) {
                            touched = null
                            scope.launch { list.scrollBy(grew.toFloat()) }
                        }
                    },
                    fold = {
                        touched = row.id
                        folds[row.id] = it
                    },
                    open = { step, isOpened ->
                        touched = row.id
                        opened[step] = isOpened
                    },
                    read,
                )
                is TalkRow.Ended -> Ended(row)
                is TalkRow.Notice -> Notice(row)
            }
        }
        if (now?.hasOlder == true) {
            item("older") {
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    val words =
                        if (talk.isReadingOlder) "Reading what was before…" else "Show what was before"
                    Link(words) {
                        talk.readOlder()
                    }
                }
            }
        }
    }
}

private fun keyOf(row: TalkRow): String = when (row) {
    is TalkRow.Said -> "said ${row.id}"
    is TalkRow.Words -> "words ${row.id}"
    is TalkRow.Steps -> "steps ${row.id}"
    is TalkRow.Ended -> "ended ${row.id}"
    is TalkRow.Notice -> "notice ${row.id}"
}

/** What the time is, by the second, while the application is in sight. */
@Composable
private fun clock(): Long {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                now = System.currentTimeMillis()
                delay(SECOND_MS)
            }
        }
    }
    return now
}

/** How long something goes on. The clocks of two devices differ a little. */
private fun timeSince(since: ULong, now: Long): String =
    timeInWords((now - since.toLong()).coerceAtLeast(0).toULong())

/** What goes on, under what was said. */
@Composable
private fun AtTheEnd(now: Talked?, isEmpty: Boolean, session: SessionView?) {
    when {
        now == null -> {}
        now.over.isNotEmpty() -> Text(now.over, style = letters.body, color = stone.failed)
        now.since > 0uL && now.asked == null ->
            Marked(Mark.WORKING, "Working · ${timeSince(now.since, clock())}", stone.working)
        !now.ready -> Marked(Mark.WORKING, "${nameOf(session)} is starting", stone.dim)
        isEmpty -> Dim("Nothing was said yet.")
    }
}

private fun nameOf(session: SessionView?): String = when (val agent = session?.agent) {
    null, "" -> "The agent"
    else -> agent.replaceFirstChar(Char::uppercase)
}

@Composable
private fun Marked(mark: Mark, words: String, color: Color) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        StateMark(mark, side = 15.dp)
        Text(words, style = letters.oursSmall, color = color)
    }
}

/** Words that do something. */
@Composable
private fun Link(
    words: String,
    color: Color = stone.dim,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .heightIn(min = 44.dp)
            .clip(Rounded)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            words,
            style = letters.oursSmall.copy(textDecoration = TextDecoration.Underline),
            color = color,
        )
    }
}

@Composable
private fun Said(said: TalkRow.Said) {
    var isWhole by rememberSaveable { mutableStateOf(false) }
    Slab(Modifier.animateContentSize(), onClick = { isWhole = !isWhole }) {
        if (said.text.isNotEmpty()) {
            Text(
                said.text,
                style = letters.body,
                color = stone.text,
                maxLines = if (isWhole) Int.MAX_VALUE else LINES_SHOWN,
                overflow = TextOverflow.Ellipsis,
            )
        }
        when (val pictures = said.pictures.toInt()) {
            0 -> {}
            1 -> Text("1 picture", style = letters.oursSmall, color = stone.dim)
            else -> Text("$pictures pictures", style = letters.oursSmall, color = stone.dim)
        }
    }
}

@Composable
private fun Ended(ended: TalkRow.Ended) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        val mark = when (ended.how) {
            Ending.DONE -> Mark.OVER
            Ending.INTERRUPTED -> Mark.ENDED
            Ending.FAILED -> Mark.FAILED
        }
        Marked(mark, ended.words, stone.dim)
        if (ended.why.isNotEmpty()) Dim(ended.why, color = stone.failed)
    }
}

@Composable
private fun Notice(notice: TalkRow.Notice) {
    if (notice.words.isEmpty()) return
    Text(
        notice.words,
        Modifier.fillMaxWidth(),
        style = if (notice.ours) letters.oursSmall else letters.small,
        color = stone.dim,
        textAlign = if (notice.ours) TextAlign.Center else TextAlign.Start,
    )
}

// --------------------------------------------------------------------- Steps

/** What the agent did, in one line that a touch unfolds. While it goes on,
 * what it is at is under it. */
@Composable
private fun Steps(
    row: TalkRow.Steps,
    isWhole: Boolean,
    goesOn: Boolean,
    opened: Map<ULong, Boolean>,
    modifier: Modifier,
    fold: (Boolean) -> Unit,
    open: (ULong, Boolean) -> Unit,
    read: (Reading) -> Unit,
) {
    val shown = when {
        isWhole -> row.steps
        row.words.isEmpty() || goesOn -> row.steps.filter { it.state == StepMark.RUNNING }
        else -> emptyList()
    }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (row.words.isNotEmpty()) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .clip(Rounded)
                    .clickable(role = Role.Button) { fold(!isWhole) }
                    .heightIn(min = 40.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(if (isWhole) "⌄" else "›", style = letters.body, color = stone.dim)
                Text(row.words, style = letters.oursSmall, color = stone.dim)
            }
        }
        if (shown.isNotEmpty()) {
            Slab(padding = PaddingValues(6.dp)) {
                for (step in shown) {
                    Step(step, opened[step.id] == true, { open(step.id, it) }, read)
                }
            }
        }
    }
}

@Composable
private fun Step(
    step: StepView,
    isOpened: Boolean,
    open: (Boolean) -> Unit,
    read: (Reading) -> Unit,
) {
    val hasMore = step.detail.isNotEmpty() || step.output.isNotEmpty() || step.lines.isNotEmpty()
    Column {
        Row(
            Modifier
                .fillMaxWidth()
                .clip(Rounded)
                .clickable(enabled = hasMore, role = Role.Button) { open(!isOpened) }
                .heightIn(min = 40.dp)
                .padding(horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StateMark(
                when (step.state) {
                    StepMark.RUNNING -> Mark.WORKING
                    StepMark.DONE, StepMark.LEFT -> Mark.OVER
                    StepMark.FAILED -> Mark.FAILED
                    StepMark.REFUSED -> Mark.ENDED
                },
                side = 13.dp,
            )
            Text(step.verb, style = letters.oursSmall, color = stone.text)
            Text(
                step.what,
                Modifier.weight(1f),
                style = code(),
                color = stone.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Counts(step.added, step.removed)
            if (step.besides.isNotEmpty()) {
                Text(
                    step.besides,
                    Modifier.widthIn(max = 130.dp),
                    style = letters.oursSmall,
                    color = stone.dim,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (isOpened && hasMore) OpenedStep(step) { read(Reading.Step(step.verb, step)) }
    }
}

@Composable
private fun code() =
    letters.small.copy(fontFamily = letters.mono, fontSize = 13.sp, lineHeight = 19.sp)

@Composable
private fun Counts(added: ULong, removed: ULong) {
    if (added > 0uL) Text("+$added", style = code(), color = stone.added)
    if (removed > 0uL) Text("−$removed", style = code(), color = stone.removed)
}

/** What a step is about and gave: its start, and a way to the rest. */
@Composable
private fun OpenedStep(step: StepView, readAll: () -> Unit) {
    val lines = linesOf(step, step.output)
    val isCut = lines.size > LINES_SHOWN || step.moreOutput || step.moreLines
    Column(Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 6.dp)) {
        Column(
            Modifier.fillMaxWidth().clip(Rounded).background(stone.background)
                .padding(vertical = 6.dp),
        ) {
            for (line in lines.take(LINES_SHOWN)) Line(line, maxLines = 4)
        }
        if (isCut) Link("Show all of it", onClick = readAll)
    }
}

/** What there is to read of a step, line by line. */
private fun linesOf(step: StepView, output: String): List<TalkLine> = buildList {
    fun text(text: String) =
        text.trimEnd().replace("\t", "    ").lineSequence()
            .forEach { add(TalkLine(LineKind.TEXT, 0u, it)) }
    if (step.detail.isNotEmpty()) text(step.detail)
    addAll(step.lines)
    if (output.isNotEmpty() && (step.lines.isEmpty() || step.state == StepMark.FAILED)) {
        if (isNotEmpty()) add(TalkLine(LineKind.APART, 0u, ""))
        text(output)
    }
}

/** A line of code, which goes on under itself when it is long. */
@Composable
private fun Line(line: TalkLine, maxLines: Int = Int.MAX_VALUE) {
    val (ground, sign, ink) = when (line.kind) {
        LineKind.ADDED -> Triple(stone.addedWash, "+", stone.added)
        LineKind.REMOVED -> Triple(stone.removedWash, "−", stone.removed)
        LineKind.APART -> Triple(stone.background, "", stone.dim)
        LineKind.NAME, LineKind.TEXT, LineKind.SAME -> Triple(null, "", stone.dim)
    }
    Row(
        Modifier
            .fillMaxWidth()
            .then(if (ground != null) Modifier.background(ground) else Modifier)
            .padding(horizontal = 10.dp),
    ) {
        val isOfFile = line.kind in listOf(LineKind.SAME, LineKind.ADDED, LineKind.REMOVED)
        if (isOfFile) {
            Text(
                if (line.number > 0u) "${line.number}" else "",
                Modifier.widthIn(min = 30.dp),
                style = code(),
                color = ink,
            )
            Text(
                sign,
                Modifier.widthIn(min = 16.dp),
                style = code(),
                color = ink,
                textAlign = TextAlign.Center,
            )
        }
        when (line.kind) {
            LineKind.NAME -> Dim(line.text, Modifier.padding(top = 6.dp))
            else -> Text(
                line.text,
                Modifier.weight(1f),
                style = code(),
                color = if (line.kind == LineKind.APART) stone.dim else stone.text,
                maxLines = maxLines,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** Lines there can be thousands of: only those that are seen are laid out. */
@Composable
private fun Lines(
    lines: List<TalkLine>,
    modifier: Modifier,
    state: LazyListState = rememberLazyListState(),
) {
    SelectionContainer(modifier) {
        LazyColumn(Modifier.fillMaxSize(), state, PaddingValues(vertical = 6.dp)) {
            items(lines) { Line(it) }
        }
    }
}

/** All that a step is about and gave. */
@Composable
private fun StepPage(talk: TalkState, title: String, step: StepView, back: () -> Unit) {
    var lines by remember { mutableStateOf(linesOf(step, step.output)) }
    var said by remember { mutableStateOf(if (step.moreOutput) "Reading…" else "") }
    LaunchedEffect(step.id) {
        if (!step.moreOutput) {
            if (step.moreLines) said = "Not all of the change is here: it is on the computer."
            return@LaunchedEffect
        }
        val trouble = talk.ask { core ->
            val output = core.readOutput(step.id)
            lines = linesOf(step, output.text)
            said = if (output.cut) "There is more, on the computer." else ""
        }
        if (trouble != null) said = trouble
    }
    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        TopLine(title, back) { Counts(step.added, step.removed) }
        Text(
            step.what,
            Modifier.padding(horizontal = 18.dp, vertical = 4.dp),
            style = code(),
            color = stone.dim,
        )
        Lines(lines, Modifier.weight(1f).fillMaxWidth())
        if (said.isNotEmpty()) Dim(said, Modifier.padding(18.dp, 8.dp))
    }
}

// ------------------------------------------------------------------- Besides

@Composable
private fun InBackground(talk: TalkState, task: Background) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            "In the background · ${timeSince(task.since, clock())}",
            style = letters.oursSmall,
            color = stone.dim,
        )
        Text(
            task.what,
            Modifier.weight(1f),
            style = letters.small,
            color = stone.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Link("Stop") { talk.does("It could not be stopped") { it.stopTask(task.id) } }
    }
}

@Composable
private fun NotRead(talk: TalkState, said: Unread, isAtWork: Boolean) {
    Slab(padding = PaddingValues(start = 14.dp, end = 8.dp, top = 8.dp)) {
        Text(
            said.text,
            style = letters.body,
            color = stone.text,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (isAtWork) "Sent, read after this step" else "Sent, read once it is there",
                Modifier.weight(1f),
                style = letters.oursSmall,
                color = stone.dim,
            )
            if (said.key.isNotEmpty()) {
                Link("Take back") {
                    // It is written again, to be changed.
                    if (talk.written.isBlank()) talk.written = said.text
                    talk.does("It could not be taken back") { it.takeBack(said.key) }
                }
            } else {
                Box(Modifier.height(44.dp))
            }
        }
    }
}

// ------------------------------------------------------------- What it asks

/** What the agent cannot go on without, in gold. It is allowed here when all
 * of it is in sight, and otherwise where all of it is read. */
@Composable
private fun Asked(talk: TalkState, asked: AskedView, count: Int, readAll: () -> Unit) {
    var isThere by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(SETTLED_MS)
        isThere = true
    }
    // Nobody hears an answer once it is closed, or its computer is lost.
    val isSettled = isThere && talk.said.isEmpty()
    val scroll = rememberScrollState()
    Column(
        Modifier
            .fillMaxWidth()
            .clip(Rounded)
            .background(stone.wash)
            .border(1.dp, stone.washLine, Rounded)
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StateMark(Mark.WAITING, side = 17.dp)
            Text(asked.question, Modifier.weight(1f), style = letters.strong, color = stone.text)
            if (count > 1) Text("1 of $count", style = letters.oursSmall, color = stone.goldText)
        }
        if (asked.why.isNotEmpty()) Dim(asked.why, color = stone.goldText)
        when (val what = asked.what) {
            is AskedWhat.Step -> {
                val step = what.step
                Field(Modifier.heightIn(max = 220.dp).verticalScroll(scroll, enabled = false)) {
                    AskedFile(step)
                    for (line in step.lines.take(LINES_ASKED)) Line(line)
                }
                val isWhole =
                    scroll.maxValue == 0 && step.lines.size <= LINES_ASKED && step.left.isEmpty()
                Answers(talk, asked, "Allow once", "Refuse", isSettled, readAll.takeIf { !isWhole })
            }
            is AskedWhat.Plan -> {
                Field(
                    Modifier.heightIn(max = 220.dp).verticalScroll(scroll, enabled = false)
                        .padding(horizontal = 12.dp, vertical = 4.dp),
                ) { Prose(what.text) }
                val isWhole = scroll.maxValue == 0
                Answers(talk, asked, "Go on", "Not yet", isSettled, readAll.takeIf { !isWhole })
            }
            is AskedWhat.Questions -> Questions(talk, asked, what, isSettled)
            AskedWhat.Unknown -> {
                Dim("This version cannot show it: answer it on the computer.", color = stone.goldText)
                Press("Refuse", enabled = isSettled) {
                    talk.answers(asked) { it.refuse(asked.id, "") }
                }
            }
        }
    }
}

@Composable
private fun Field(modifier: Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .clip(Rounded)
            .background(stone.raised)
            .border(1.dp, stone.washLine, Rounded)
            .then(modifier)
            .padding(vertical = 8.dp),
        content = content,
    )
}

@Composable
private fun AskedFile(step: AskedStepView) {
    if (step.file.isEmpty()) return
    Row(
        Modifier.padding(start = 10.dp, end = 10.dp, bottom = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(step.file, Modifier.weight(1f), style = code(), color = stone.text)
        Counts(step.added, step.removed)
    }
}

@Composable
private fun Answers(
    talk: TalkState,
    asked: AskedView,
    allow: String,
    refuse: String,
    isSettled: Boolean,
    readAll: (() -> Unit)?,
) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (readAll != null) {
            Press("Read all of it", Modifier.weight(1f), Kind.Main, onClick = readAll)
        } else {
            Press(allow, Modifier.weight(1f), Kind.Main, enabled = isSettled) {
                talk.answers(asked) { it.allow(asked.id) }
            }
        }
        Press(refuse, Modifier.weight(1f), enabled = isSettled) {
            talk.answers(asked) { it.refuse(asked.id, "") }
        }
    }
}

@Composable
private fun Questions(
    talk: TalkState,
    asked: AskedView,
    what: AskedWhat.Questions,
    isSettled: Boolean,
) {
    var chosen by remember { mutableStateOf(List(what.questions.size) { emptyList<String>() }) }
    Column(
        Modifier.heightIn(max = 340.dp).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        what.questions.forEachIndexed { at, question ->
            Text(question.question, style = letters.body, color = stone.text)
            for (choice in question.choices) {
                val isChosen = choice.label in chosen[at]
                Slab(
                    chosen = isChosen,
                    onClick = {
                        val labels = when {
                            isChosen -> chosen[at] - choice.label
                            question.several -> chosen[at] + choice.label
                            else -> listOf(choice.label)
                        }
                        chosen = chosen.toMutableList().also { it[at] = labels }
                    },
                    padding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
                ) {
                    Text(choice.label, style = letters.body, color = stone.text)
                    if (choice.about.isNotEmpty()) Dim(choice.about)
                }
            }
        }
    }
    Press(
        "Answer",
        Modifier.fillMaxWidth(),
        Kind.Main,
        enabled = isSettled && chosen.isNotEmpty() && chosen.all { it.isNotEmpty() },
    ) {
        val answers = chosen.map { Chosen(it, "") }
        talk.answers(asked) { it.answer(asked.id, answers) }
    }
}

/** All that the agent asks to do, over the whole screen. It is allowed once
 * its end was in sight: what matters may be in the last line. */
@Composable
private fun AskedPage(talk: TalkState, asked: AskedView, back: () -> Unit) {
    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        when (val what = asked.what) {
            is AskedWhat.Step -> AskedStepPage(talk, asked, what.step, back)
            is AskedWhat.Plan -> {
                val scroll = rememberScrollState()
                val end = rememberEnd(scroll, true) { scroll.viewportSize > 0 }
                TopLine(asked.question, back)
                Column(
                    Modifier.weight(1f).verticalScroll(scroll).padding(18.dp, 8.dp),
                ) { SelectionContainer { Prose(what.text) } }
                Foot(talk, asked, "Go on", "Not yet", end, "")
            }
            is AskedWhat.Questions, AskedWhat.Unknown -> {}
        }
    }
}

@Composable
private fun ColumnScope.AskedStepPage(
    talk: TalkState,
    asked: AskedView,
    shown: AskedStepView,
    back: () -> Unit,
) {
    var step by remember { mutableStateOf(shown) }
    var said by remember { mutableStateOf(if (step.left.isEmpty()) "" else "Reading…") }
    LaunchedEffect(asked.id) {
        if (step.left.isEmpty()) return@LaunchedEffect
        val trouble = talk.ask { step = it.readAsked(asked.id) }
        said = when {
            trouble != null -> trouble
            step.left.isEmpty() -> ""
            else -> "${step.left}. Allow it on the computer."
        }
    }
    val list = rememberLazyListState()
    val isHere = step.left.isEmpty()
    val end = rememberEnd(list, isHere) { list.layoutInfo.totalItemsCount > 0 }
    TopLine(asked.question, back) {
        if (isHere) {
            Text("${step.lines.size} lines", style = letters.oursSmall, color = stone.dim)
        }
    }
    if (asked.why.isNotEmpty()) {
        Dim(asked.why, Modifier.padding(horizontal = 18.dp, vertical = 4.dp), stone.goldText)
    }
    Box(Modifier.padding(horizontal = 8.dp)) { AskedFile(step) }
    Lines(step.lines, Modifier.weight(1f).fillMaxWidth().background(stone.raised), list)
    Foot(talk, asked, "Allow once", "Refuse", end.takeIf { isHere }, said)
}

/** Whether the end of something was in sight, and how to go further. */
private class End(val isReached: Boolean, val readOn: () -> Unit)

/** `isHere`: all of it is laid out in `scroll`, once `isLaidOut`. */
@Composable
private fun rememberEnd(scroll: ScrollableState, isHere: Boolean, isLaidOut: () -> Boolean): End {
    var isReached by remember { mutableStateOf(false) }
    LaunchedEffect(isHere) {
        if (!isHere) return@LaunchedEffect
        // What was just put there is laid out first.
        withFrameNanos {}
        withFrameNanos {}
        snapshotFlow { isLaidOut() && !scroll.canScrollForward }.first { it }
        isReached = true
    }
    val scope = rememberCoroutineScope()
    val page = with(LocalDensity.current) { PAGE_READ.toPx() }
    return End(isReached) { scope.launch { scroll.animateScrollBy(page) } }
}

/** `end`: nothing while a part of it is missing. */
@Composable
private fun Foot(
    talk: TalkState,
    asked: AskedView,
    allow: String,
    refuse: String,
    end: End?,
    said: String,
) {
    Column(
        Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // Nobody hears an answer once it is closed, or its computer is lost.
        val isHeard = talk.said.isEmpty()
        if (said.isNotEmpty()) Dim(said, color = stone.goldText)
        if (!isHeard) Dim(talk.said)
        talk.trouble?.let { Dim(it, color = stone.failed) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (end != null && !end.isReached) {
                Press("Read on", Modifier.weight(1f), onClick = end.readOn)
            } else {
                // A finger that was reading on does not allow it.
                var isSettled by remember { mutableStateOf(false) }
                LaunchedEffect(Unit) {
                    delay(SETTLED_MS)
                    isSettled = true
                }
                val isAllowed = end != null && isSettled && isHeard
                Press(allow, Modifier.weight(1f), Kind.Main, enabled = isAllowed) {
                    talk.answers(asked) { it.allow(asked.id) }
                }
            }
            Press(refuse, Modifier.weight(1f), enabled = isHeard) {
                talk.answers(asked) { it.refuse(asked.id, "") }
            }
        }
    }
}

// ------------------------------------------------------------------- The box

/** What is written goes to the agent: as what the user says, or as the answer
 * to what it asks. */
@Composable
private fun WriteLine(talk: TalkState, now: Talked?, session: SessionView?) {
    val asked = now?.asked
    val isOver = now != null && now.over.isNotEmpty()
    val isWritten = talk.written.isNotBlank()
    Row(
        verticalAlignment = Alignment.Bottom,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Writing(
            talk.written,
            {
                talk.written = it
                talk.trouble = null
            },
            when {
                isOver -> "Nothing more can be said here"
                asked?.what is AskedWhat.Questions -> "Or answer in your own words"
                asked?.what is AskedWhat.Plan -> "Or say what to change"
                asked != null -> "Or say what to do instead"
                session?.agent.isNullOrEmpty() -> "Write to the agent"
                else -> "Write to ${nameOf(session)}"
            },
            Modifier.weight(1f),
            maxLines = 5,
        )
        if (!isWritten && asked == null && now != null && now.since > 0uL) {
            Press("Stop") { talk.does("It could not be stopped") { it.interrupt() } }
        } else {
            val canSend = isWritten && now != null && !isOver && talk.said.isEmpty()
            Press("Send", kind = Kind.Main, enabled = canSend) {
                talk.send(asked)
            }
        }
    }
}
