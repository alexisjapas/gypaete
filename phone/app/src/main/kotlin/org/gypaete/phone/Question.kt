package org.gypaete.phone

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.gypaete.core.Answer
import org.gypaete.core.Document
import org.gypaete.core.Phone
import org.gypaete.core.QuestionView
import org.gypaete.core.Trouble

/** What an agent asks, and the answer to it. */
@Composable
fun QuestionPage(
    gypaete: Gypaete,
    phone: Phone,
    asked: QuestionView?,
    back: () -> Unit,
    open: (Shown) -> Unit,
) {
    // It stays as it was read once it is answered, here or on a computer.
    var kept by remember { mutableStateOf(asked) }
    if (asked != null && asked != kept) kept = asked
    val question = kept
    if (question == null) {
        Page("Question", back) { Dim("It waits no longer.") }
        return
    }
    val count = question.queries.size
    var choices by rememberSaveable { mutableStateOf(List(count) { -1 }) }
    var notes by rememberSaveable { mutableStateOf(List(count) { "" }) }
    var isSending by remember { mutableStateOf(false) }
    var said by remember { mutableStateOf<String?>(null) }
    var document by remember { mutableStateOf<Document?>(null) }
    var readsIt by rememberSaveable { mutableStateOf(false) }
    val isOpen = asked != null
    val isWhole = (0 until count).all { choices[it] >= 0 || notes[it].isNotBlank() }

    document?.takeIf { readsIt }?.let { shown ->
        androidx.activity.compose.BackHandler { readsIt = false }
        Page(shown.name, { readsIt = false }) { Prose(shown.text) }
        return
    }
    LaunchedEffect(readsIt) {
        if (!readsIt || document != null) return@LaunchedEffect
        try {
            document = withContext(Dispatchers.IO) { phone.readDocument(question.id) }
        } catch (trouble: Trouble) {
            said = trouble.words()
            readsIt = false
        }
    }

    Page(
        question.place.ifEmpty { "Question" },
        back,
        bottom = {
            said?.let { Dim(it, color = stone.failed) }
            if (isOpen || isSending) {
                Press(
                    if (isSending) "Sending…" else "Answer",
                    Modifier.fillMaxWidth(),
                    Kind.Main,
                    enabled = isWhole && !isSending && question.reached,
                ) {
                    isSending = true
                    said = null
                    val answers = (0 until count).map {
                        Answer(choices[it].takeIf { at -> at >= 0 }?.toUInt(), notes[it].trim())
                    }
                    // It goes on if the page is left.
                    gypaete.scope.launch {
                        var isGiven = true
                        val trouble = attempt { isGiven = phone.answer(question.id, answers) }
                        isSending = false
                        when {
                            trouble != null -> said = trouble
                            isGiven -> back()
                            else -> said = "Your answer is kept, but the agent that asked is gone: " +
                                "give it to another one on the computer."
                        }
                    }
                }
                if (!question.reached) Dim("${question.computer} does not answer for now.")
            } else if (said == null) {
                Dim("It was answered.")
            }
        },
    ) {
        Text(question.title, style = letters.page, color = stone.text)
        if (question.context.isNotBlank()) Prose(question.context)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (question.document.isNotEmpty()) {
                Press(if (readsIt) "Opening…" else "Read it") { readsIt = true }
            }
            question.session?.let { session ->
                Press("Its terminal") { open(Shown.Session(session)) }
            }
        }
        question.queries.forEachIndexed { at, query ->
            if (query.text.isNotBlank() && query.text != question.title) {
                Text(query.text, style = letters.strong, color = stone.text)
            }
            if (query.why.isNotBlank()) Dim(query.why)
            query.choices.forEachIndexed { index, choice ->
                Slab(
                    chosen = choices[at] == index,
                    onClick = {
                        val now = if (choices[at] == index) -1 else index
                        choices = choices.toMutableList().also { it[at] = now }
                    },
                ) {
                    Text(choice, style = letters.body, color = stone.text)
                    if (query.recommended == index.toUInt()) {
                        Text("Recommended", style = letters.oursSmall, color = stone.goldText)
                    }
                }
            }
            Writing(
                notes[at],
                { text -> notes = notes.toMutableList().also { it[at] = text } },
                if (query.choices.isEmpty()) "Your answer" else "Something to add, or another answer",
            )
        }
    }
}

/** A box to write in. */
@Composable
fun Writing(
    text: String,
    change: (String) -> Unit,
    hint: String,
    modifier: Modifier = Modifier,
    maxLines: Int = 8,
) {
    BasicTextField(
        value = text,
        onValueChange = change,
        modifier = modifier.fillMaxWidth(),
        textStyle = letters.body.copy(color = stone.text),
        cursorBrush = SolidColor(stone.accent),
        maxLines = maxLines,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        decorationBox = { inner ->
            androidx.compose.foundation.layout.Box(
                Modifier
                    .fillMaxWidth()
                    .then(
                        Modifier.boxed(BorderStroke(1.dp, stone.line), stone.raised),
                    ),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (text.isEmpty()) Dim(hint)
                inner()
            }
        },
    )
}
