package org.gypaete.phone

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.gypaete.core.ComputerState
import org.gypaete.core.Now
import org.gypaete.core.Phone
import org.gypaete.core.Trouble

/** Full once it is connected. */
@Composable
fun Dot(isConnected: Boolean) {
    val stone = stone
    Canvas(Modifier.size(9.dp)) {
        if (isConnected) {
            drawCircle(stone.done)
        } else {
            drawCircle(stone.dim, size.width / 2 - 1.dp.toPx() / 2, style = Stroke(1.dp.toPx()))
        }
    }
}

@Composable
fun ComputersPage(
    gypaete: Gypaete,
    phone: Phone,
    now: Now,
    back: () -> Unit,
    open: (Shown) -> Unit,
) {
    var forgets by remember { mutableStateOf<String?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    Page(
        "Computers",
        back,
        bottom = {
            Press("Pair another computer", Modifier.fillMaxWidth()) { open(Shown.Pair) }
        },
    ) {
        trouble?.let { Dim(it, color = stone.failed) }
        for (computer in now.computers) {
            Slab {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Dot(computer.state is ComputerState.Connected)
                    Text(
                        computer.name,
                        Modifier.weight(1f),
                        style = letters.strong,
                        color = stone.text,
                    )
                    Press("Forget") { forgets = computer.name }
                }
                Dim(
                    when (val state = computer.state) {
                        ComputerState.Reaching -> "Being reached"
                        is ComputerState.Connected ->
                            if (state.throughRelay) "Connected through a relay" else "Connected directly"
                        is ComputerState.Away -> state.why.replaceFirstChar(Char::uppercase)
                    },
                )
            }
        }
        Dim(
            "The phone is only connected while Gypaete is on the screen. If you lose it, forget " +
                "it on each computer: it gets in no more.",
        )
    }
    forgets?.let { name ->
        AlertDialog(
            onDismissRequest = { forgets = null },
            containerColor = stone.raised,
            title = { Text("Forget $name?", style = letters.section, color = stone.title) },
            text = {
                Text(
                    "The phone no longer reaches it, until it reads its code again. Forget the " +
                        "phone on $name as well.",
                    style = letters.body,
                    color = stone.text,
                )
            },
            dismissButton = { Press("Keep it") { forgets = null } },
            confirmButton = {
                Press("Forget it", kind = Kind.Main) {
                    forgets = null
                    gypaete.scope.launch {
                        trouble = attempt { phone.forget(name) }
                    }
                }
            },
        )
    }
}

/** Asks something of the core, away from the screen: what went wrong, or nothing. */
suspend fun attempt(ask: () -> Unit): String? = withContext(Dispatchers.IO) {
    try {
        ask()
        null
    } catch (trouble: Trouble) {
        trouble.words()
    }
}
