package org.gypaete.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import org.gypaete.core.Mark
import org.gypaete.core.Phone
import org.gypaete.core.PhoneKey
import org.gypaete.core.SessionView
import org.gypaete.core.Trouble
import kotlinx.coroutines.launch

/** A session: the conversation of its agent, or its terminal. */
@Composable
fun SessionPage(
    gypaete: Gypaete,
    phone: Phone,
    id: String,
    session: SessionView?,
    back: () -> Unit,
) {
    // One that is not listed for a moment stays what it was.
    var talks by rememberSaveable { mutableStateOf<Boolean?>(null) }
    if (session != null && session.talks != talks) talks = session.talks
    var title by rememberSaveable { mutableStateOf("Session") }
    if (session != null && session.title != title) title = session.title
    when (talks) {
        null -> Page(title, back) { Dim("It is no longer there, or its computer does not answer.") }
        true -> TalkPage(gypaete, phone, id, title, session, back)
        false -> TerminalPage(phone, id, title, session, back)
    }
}

/** The state of a session, at the end of the line with its title. */
@Composable
fun StateOf(session: SessionView) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            inWords(session.mark),
            style = letters.oursSmall,
            color = if (session.mark == Mark.WAITING) stone.goldText else colorOf(session.mark),
        )
        StateMark(session.mark)
    }
}

/** Its terminal, the keys a phone lacks, and a word to its agent. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TerminalPage(
    phone: Phone,
    id: String,
    title: String,
    session: SessionView?,
    back: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val terminal = remember(id) { TerminalState(scope) }
    LaunchedEffect(id) { terminal.show(phone, id) }
    var words by rememberSaveable { mutableStateOf("") }
    var trouble by remember { mutableStateOf<String?>(null) }
    val waits = session?.mark == Mark.WAITING
    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        TopLine(title, back) { if (session != null) StateOf(session) }
        if (waits && session.detail.isNotEmpty()) {
            Dim(
                session.detail,
                Modifier.fillMaxWidth().background(stone.wash).padding(18.dp, 8.dp),
                stone.goldText,
            )
        }
        Terminal(
            terminal,
            isTyping = WindowInsets.isImeVisible,
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .background(terminal.background ?: stone.background)
                .padding(horizontal = 4.dp, vertical = 6.dp),
        )
        if (terminal.said.isNotEmpty()) Dim(terminal.said, Modifier.padding(18.dp, 6.dp))
        Keys(terminal)
        trouble?.let { Dim(it, Modifier.padding(horizontal = 18.dp), stone.failed) }
        Row(
            Modifier.padding(start = 12.dp, end = 12.dp, bottom = 10.dp),
            verticalAlignment = Alignment.Bottom,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Writing(
                words,
                {
                    words = it
                    trouble = null
                },
                when {
                    waits -> "Answer with the keys above"
                    session?.agent.isNullOrEmpty() -> "A command"
                    else -> "Something for the agent"
                },
                Modifier.weight(1f),
                maxLines = 5,
            )
            Press("Send", kind = Kind.Main, enabled = words.isNotBlank() && !waits) {
                val told = words
                words = ""
                terminal.act { screen ->
                    try {
                        phone.say(screen, id, told)
                    } catch (refused: Trouble) {
                        // What was written is not lost.
                        scope.launch {
                            trouble = refused.words()
                            if (words.isEmpty()) words = told
                        }
                    }
                }
            }
        }
    }
}

/** The keys that answer a program, and that the keyboard of a phone lacks. */
@Composable
private fun Keys(terminal: TerminalState) {
    Row(
        Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Key("Esc", "Escape") { terminal.press(PhoneKey.ESCAPE) }
        Key("↑", "Up") { terminal.press(PhoneKey.UP) }
        Key("↓", "Down") { terminal.press(PhoneKey.DOWN) }
        Key("⏎", "Enter") { terminal.press(PhoneKey.ENTER) }
        for (number in 1..4) Key("$number", "$number") { terminal.type("$number") }
        Key("⇥", "Tab") { terminal.press(PhoneKey.TAB) }
        Key("⇤", "Shift and Tab") { terminal.press(PhoneKey.TAB, shift = true) }
        Key("←", "Left") { terminal.press(PhoneKey.LEFT) }
        Key("→", "Right") { terminal.press(PhoneKey.RIGHT) }
        Key("⌫", "Backspace") { terminal.press(PhoneKey.BACKSPACE) }
        Key("^C", "Control and C") { terminal.type("c", control = true) }
        Key("^D", "Control and D") { terminal.type("d", control = true) }
    }
}

@Composable
private fun Key(sign: String, name: String, onClick: () -> Unit) {
    Box(
        Modifier
            .height(44.dp)
            .widthIn(min = 46.dp)
            .clip(Rounded)
            .background(stone.raised)
            .border(1.dp, stone.line, Rounded)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = name }
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(sign, style = letters.body.copy(fontFamily = letters.mono), color = stone.text)
    }
}
