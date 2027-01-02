package org.gypaete.phone

import android.graphics.Color
import android.os.Bundle
import android.os.Parcelable
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.parcelize.Parcelize
import org.gypaete.core.Phone
import org.gypaete.core.Wait

/** What is shown, over what is under it. */
sealed interface Shown : Parcelable {
    @Parcelize
    data object Home : Shown

    @Parcelize
    data object Computers : Shown

    @Parcelize
    data object Pair : Shown

    @Parcelize
    data class Ask(val id: Long) : Shown

    @Parcelize
    data class Session(val id: String) : Shown

    @Parcelize
    data class Ready(val repository: String, val worktree: String) : Shown
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val gypaete = application as Gypaete
        setContent {
            val isDark = isSystemInDarkTheme()
            // The page goes on under the buttons of the system, without the
            // band that is there by default.
            LaunchedEffect(isDark) {
                val bars = if (isDark) {
                    SystemBarStyle.dark(Color.TRANSPARENT)
                } else {
                    SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
                }
                enableEdgeToEdge(bars, bars)
            }
            GypaeteTheme { Gypaete(gypaete) }
        }
    }
}

@Composable
private fun Gypaete(gypaete: Gypaete) {
    val core by gypaete.core.collectAsStateWithLifecycle()
    Box(Modifier.fillMaxSize().background(stone.background)) {
        when (val core = core) {
            // Too short for anything to be said.
            Core.Starting -> {}
            is Core.Broken -> Page("Gypaete", null) {
                Dim("Gypaete cannot start: ${core.why}", color = stone.failed)
            }
            is Core.Running -> Pages(gypaete, core.phone)
        }
    }
}

private const val SLIDE_MS = 220

@Composable
private fun Pages(gypaete: Gypaete, phone: Phone) {
    val now by gypaete.now.collectAsStateWithLifecycle()
    var stack by rememberSaveable { mutableStateOf(listOf<Shown>(Shown.Home)) }
    val isDark = isSystemInDarkTheme()
    LaunchedEffect(phone, isDark) { gypaete.withPhone { it.setDark(isDark) } }
    val open = { page: Shown -> stack = stack + page }
    val back = { if (stack.size > 1) stack = stack.dropLast(1) }
    BackHandler(stack.size > 1, back)
    AnimatedContent(
        targetState = stack,
        transitionSpec = {
            val way = if (targetState.size >= initialState.size) 1 else -1
            (slideInHorizontally(tween(SLIDE_MS)) { way * it / 5 } + fadeIn(tween(SLIDE_MS)))
                .togetherWith(
                    slideOutHorizontally(tween(SLIDE_MS)) { -way * it / 5 } +
                        fadeOut(tween(SLIDE_MS / 2)),
                )
        },
        contentKey = { it.last() },
        label = "page",
    ) { shown ->
        when (val page = shown.last()) {
            Shown.Home -> HomePage(now, open) { phone.tryAgain() }
            Shown.Computers -> ComputersPage(gypaete, phone, now, back, open)
            Shown.Pair -> PairPage(phone, back)
            is Shown.Ask -> {
                val questions = now.waits.filterIsInstance<Wait.Question>()
                val question = questions.find { it.question.id.toLong() == page.id }?.question
                QuestionPage(gypaete, phone, question, back, open)
            }
            is Shown.Session -> {
                val sessions = now.projects.asSequence().flatMap { it.places }.flatMap { it.sessions }
                SessionPage(gypaete, phone, page.id, sessions.find { it.id == page.id }, back)
            }
            is Shown.Ready -> {
                val ready = now.waits.filterIsInstance<Wait.Ready>().map { it.ready }.find {
                    it.repository == page.repository && it.worktree == page.worktree
                }
                ReadyPage(gypaete, phone, ready, back, open)
            }
        }
    }
}
