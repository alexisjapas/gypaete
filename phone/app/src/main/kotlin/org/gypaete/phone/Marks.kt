package org.gypaete.phone

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.gypaete.core.Mark

/** How long the lids of what works take to go round. */
private const val TURN_MS = 2600

/** The state of a session, told by its shape as much as by its color. */
@Composable
fun StateMark(mark: Mark, modifier: Modifier = Modifier, side: Dp = 20.dp) {
    val stone = stone
    val color = colorOf(mark)
    val turn = if (mark == Mark.WORKING) {
        rememberInfiniteTransition(label = "works").animateFloat(
            initialValue = 0f,
            targetValue = 360f,
            animationSpec = infiniteRepeatable(tween(TURN_MS, easing = LinearEasing)),
            label = "lids",
        )
    } else {
        null
    }
    Canvas(modifier.size(side)) {
        val unit = size.width / 16f
        fun at(x: Float, y: Float) = Offset(x * unit, y * unit)
        fun line(width: Float, draw: Path.() -> Unit) =
            drawPath(Path().apply(draw), color, style = Stroke(width * unit, cap = StrokeCap.Round))
        when (mark) {
            // An open eye: it looks at whoever it waits for.
            Mark.WAITING -> {
                drawCircle(color, 6.75f * unit)
                drawCircle(stone.onGold, 2.5f * unit)
            }
            Mark.WORKING -> rotate(turn?.value ?: 0f) { lids(color, unit, 100f) }
            Mark.IDLE -> lids(color, unit, 110f)
            Mark.OVER -> lids(color, unit, 150f)
            Mark.PROGRAM -> line(1.5f) {
                moveTo(2.75f * unit, 4.5f * unit)
                lineTo(6.75f * unit, 8f * unit)
                lineTo(2.75f * unit, 11.5f * unit)
                moveTo(8.75f * unit, 12f * unit)
                lineTo(13.25f * unit, 12f * unit)
            }
            Mark.ENDED, Mark.FAILED ->
                drawRect(color, at(5f, 5f), Size(6f * unit, 6f * unit))
            // A closed eye.
            Mark.STOPPED -> line(1.8f) {
                moveTo(2.25f * unit, 6.75f * unit)
                quadraticTo(8f * unit, 12.75f * unit, 13.75f * unit, 6.75f * unit)
            }
        }
    }
}

/** The two lids, each so many degrees of the eye. */
private fun DrawScope.lids(color: Color, unit: Float, degrees: Float) {
    val radius = 6f * unit
    val corner = Offset(center.x - radius, center.y - radius)
    val whole = Size(radius * 2, radius * 2)
    for (middle in listOf(-90f, 90f)) {
        drawArc(
            color = color,
            startAngle = middle - degrees / 2,
            sweepAngle = degrees,
            useCenter = false,
            topLeft = corner,
            size = whole,
            style = Stroke(2f * unit, cap = StrokeCap.Round),
        )
    }
}

/** The work of a worktree is ready. */
@Composable
fun ReadyMark(modifier: Modifier = Modifier, side: Dp = 20.dp) {
    val color = stone.done
    Canvas(modifier.size(side)) {
        val unit = size.width / 16f
        val path = Path().apply {
            moveTo(2.75f * unit, 8.5f * unit)
            lineTo(6.25f * unit, 12f * unit)
            lineTo(13.25f * unit, 4.25f * unit)
        }
        drawPath(path, color, style = Stroke(2.2f * unit, cap = StrokeCap.Round))
    }
}

@Composable
fun colorOf(mark: Mark): Color = when (mark) {
    Mark.WAITING -> stone.gold
    Mark.WORKING -> stone.working
    Mark.OVER -> stone.done
    Mark.FAILED -> stone.failed
    Mark.PROGRAM, Mark.IDLE, Mark.ENDED, Mark.STOPPED -> stone.dim
}

/** A state, in a word or two. */
fun inWords(mark: Mark): String = when (mark) {
    Mark.PROGRAM -> ""
    Mark.IDLE -> "Waits to be asked"
    Mark.WORKING -> "Works"
    Mark.WAITING -> "Waits for you"
    Mark.OVER -> "Ended its turn"
    Mark.ENDED -> "Ended"
    Mark.FAILED -> "Failed"
    Mark.STOPPED -> "Stopped"
}
