package org.gypaete.phone

import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import kotlinx.coroutines.launch
import org.gypaete.core.Phone
import org.gypaete.core.ReadyView

/** The work of a worktree that is ready, and its merge. */
@Composable
fun ReadyPage(
    gypaete: Gypaete,
    phone: Phone,
    shown: ReadyView?,
    back: () -> Unit,
    open: (Shown) -> Unit,
) {
    var kept by remember { mutableStateOf(shown) }
    if (shown != null && shown != kept) kept = shown
    val ready = kept
    if (ready == null) {
        Page("Ready", back) { Dim("It is no longer there.") }
        return
    }
    var isAsking by remember { mutableStateOf(false) }
    var isMerging by remember { mutableStateOf(false) }
    var said by remember { mutableStateOf<String?>(null) }
    Page(
        ready.place,
        back,
        bottom = {
            said?.let { Dim(it, color = stone.failed) }
            when {
                shown == null && !isMerging -> Dim("It is no longer there.")
                ready.notFromHere.isNotEmpty() && !isMerging -> Dim(ready.notFromHere)
                else -> Press(
                    if (isMerging) "Merging…" else "Merge",
                    Modifier.fillMaxWidth(),
                    Kind.Main,
                    enabled = !isMerging && ready.reached,
                ) { isAsking = true }
            }
        },
    ) {
        Text(ready.summary.ifEmpty { "Its work is ready" }, style = letters.page, color = stone.text)
        if (ready.review.isNotEmpty()) Dim(ready.review.replaceFirstChar(Char::uppercase))
        Said("What changes for you", ready.forYou)
        Said("What the reviewer says", ready.reviewerSays)
        Said("What the reviewer noted", ready.reviewerNotes.joinToString("\n") { "- $it" })
        Said("How to see it", ready.howToSee)
        Said("What could go wrong", ready.couldGoWrong)
        Said("What was not done", ready.notDone)
        ready.session?.let { session ->
            Row { Press("Its terminal") { open(Shown.Session(session)) } }
        }
    }
    if (isAsking) {
        // What is agreed to is what is read here, whatever comes meanwhile.
        val head = remember { ready.head }
        AlertDialog(
            onDismissRequest = { isAsking = false },
            containerColor = stone.raised,
            title = { Text("Merge it?", style = letters.section, color = stone.title) },
            text = {
                Text(
                    "${ready.place} goes into the main branch on ${ready.computer}. Its worktree, " +
                        "its branch and its terminals are then closed. Nothing is pushed.",
                    style = letters.body,
                    color = stone.text,
                )
            },
            dismissButton = { Press("Not now") { isAsking = false } },
            confirmButton = {
                Press("Merge", kind = Kind.Main) {
                    isAsking = false
                    isMerging = true
                    said = null
                    gypaete.scope.launch {
                        said = attempt { phone.merge(ready.repository, ready.worktree, head) }
                        isMerging = false
                        if (said == null) back()
                    }
                }
            },
        )
    }
}

@Composable
private fun Said(title: String, words: String) {
    if (words.isBlank()) return
    Section(title)
    Prose(words)
}
