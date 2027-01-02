package org.gypaete.phone

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.gypaete.core.AskedView
import org.gypaete.core.AskedWhat
import org.gypaete.core.Chosen
import org.gypaete.core.Phone
import org.gypaete.core.ScreenWatcher
import org.gypaete.core.Talk
import org.gypaete.core.TalkRow
import org.gypaete.core.Talked

/** How often what is new is taken, at most. A text that is being written
 * comes in pieces of some words, and each costs the network a journey. */
private const val PACE_MS = 200L

/**
 * A conversation, as it was last drawn by the core. `scope` goes with the
 * page, and `lasting` with the application: an answer on its way is not lost
 * when the page is left.
 */
@Stable
class TalkState(private val scope: CoroutineScope, private val lasting: CoroutineScope) {
    val rows = mutableStateListOf<TalkRow>()
    var now by mutableStateOf<Talked?>(null)
        private set

    /** What is said of the session itself: its computer is lost, it ended. */
    var said by mutableStateOf("")
        private set

    /** What could not be done last, and why. */
    var trouble by mutableStateOf<String?>(null)
    var written by mutableStateOf("")

    /** How many things were said from here. */
    var sent by mutableIntStateOf(0)
        private set
    var isReadingOlder by mutableStateOf(false)
        private set

    private var talk: Talk? = null

    /** As it was last drawn, and what is answered but not taken in yet. */
    private var latest: Talked? = null
    private var answering: String? = null

    /** Shows the conversation until it is cancelled. */
    suspend fun show(phone: Phone, session: String) {
        val changed = Channel<Unit>(Channel.CONFLATED)
        val watcher = object : ScreenWatcher {
            override fun changed() {
                changed.trySend(Unit)
            }

            override fun bell() {}

            override fun said(words: String) {
                scope.launch { said = words }
            }
        }
        val talk = withContext(Dispatchers.IO) { phone.talk(session, watcher) }
        this.talk = talk
        try {
            for (change in changed) {
                val drawn = withContext(Dispatchers.Default) { talk.draw() } ?: continue
                Snapshot.withMutableSnapshot { take(drawn) }
                delay(PACE_MS)
            }
        } finally {
            this.talk = null
            talk.destroy()
        }
    }

    private fun take(drawn: Talked) {
        val from = drawn.from.toInt()
        val to = from + drawn.replaced.toInt()
        if (to - from == drawn.rows.size) {
            drawn.rows.forEachIndexed { at, row -> rows[from + at] = row }
        } else {
            rows.removeRange(from, to)
            rows.addAll(from, drawn.rows)
        }
        latest = drawn
        showNow()
    }

    private fun showNow() {
        val drawn = latest
        val isAnswered = drawn?.asked != null && drawn.asked?.id == answering
        now = if (isAnswered) drawn.copy(asked = null) else drawn
    }

    /** Asks something of the core, away from the screen: what went wrong, or
     * nothing. */
    suspend fun ask(act: (Talk) -> Unit): String? {
        val talk = talk ?: return "It is not there yet."
        return try {
            attempt { act(talk) }
        } catch (closed: IllegalStateException) {
            "It was closed meanwhile."
        }
    }

    /** The same, for what nothing waits for. `what` is said if it fails. */
    fun does(what: String, act: (Talk) -> Unit) {
        trouble = null
        lasting.launch { ask(act)?.let { trouble = "$what: $it" } }
    }

    /** Answers what is asked, once: it goes at once, and comes back if the
     * answer did not reach the agent. */
    fun answers(asked: AskedView, act: (Talk) -> Unit) {
        trouble = null
        answering = asked.id
        showNow()
        lasting.launch {
            val failed = ask(act) ?: return@launch
            trouble = "The answer did not reach it: $failed"
            answering = null
            showNow()
        }
    }

    /** Sends what is written: as the answer to `asked`, when something is. */
    fun send(asked: AskedView?) {
        val words = written
        written = ""
        val what = asked?.what
        when {
            asked == null -> {
                trouble = null
                sent++
                lasting.launch {
                    val failed = ask { it.say(words) } ?: return@launch
                    trouble = "It was not sent: $failed"
                    // What was written is not lost.
                    if (written.isEmpty()) written = words
                }
            }
            what is AskedWhat.Questions && what.questions.size == 1 ->
                answersInWords(asked, words) { it.answer(asked.id, listOf(Chosen(emptyList(), words))) }
            else -> answersInWords(asked, words) { it.refuse(asked.id, words) }
        }
    }

    private fun answersInWords(asked: AskedView, words: String, act: (Talk) -> Unit) =
        answers(asked) { talk ->
            try {
                act(talk)
            } catch (failed: org.gypaete.core.Trouble) {
                lasting.launch { if (written.isEmpty()) written = words }
                throw failed
            }
        }

    fun readOlder() {
        if (isReadingOlder) return
        isReadingOlder = true
        scope.launch {
            ask { it.readOlder() }?.let { trouble = "What was before cannot be read: $it" }
            isReadingOlder = false
        }
    }
}
