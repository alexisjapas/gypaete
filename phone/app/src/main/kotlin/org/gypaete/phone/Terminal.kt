package org.gypaete.phone

import android.content.Context
import android.graphics.Paint
import android.graphics.Typeface
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.rememberScrollableState
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.scrollable
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.gypaete.core.Cursor
import org.gypaete.core.Phone
import org.gypaete.core.PhoneKey
import org.gypaete.core.Run
import org.gypaete.core.Screen
import org.gypaete.core.ScreenWatcher
import org.gypaete.core.Trouble

private const val OPAQUE = 0xff000000.toInt()

private fun opaque(color: UInt): Int = color.toInt() or OPAQUE

/** A terminal, as it was last drawn by the core. */
@Stable
class TerminalState(private val scope: CoroutineScope) {
    /** Raised each time what is under it changes. */
    var drawn by mutableIntStateOf(0)
        private set
    var said by mutableStateOf("")
        private set
    var isScrolledBack by mutableStateOf(false)
        private set
    var background by mutableStateOf<Color?>(null)
        private set

    internal var lines: Array<List<Run>> = emptyArray()
    internal var cursor: Cursor? = null

    /** What the user does is done in order, away from the thread that draws. */
    private val acts = Channel<(Screen) -> Unit>(Channel.UNLIMITED)
    private val changed = Channel<Unit>(Channel.CONFLATED)
    private var room: List<Int>? = null

    /** Shows the session until it is cancelled. */
    suspend fun show(phone: Phone, session: String) {
        val watcher = object : ScreenWatcher {
            override fun changed() {
                changed.trySend(Unit)
            }

            override fun bell() {}

            override fun said(words: String) {
                scope.launch { said = words }
            }
        }
        val screen = try {
            withContext(Dispatchers.IO) { phone.open(session, watcher) }
        } catch (trouble: Trouble) {
            said = trouble.words()
            return
        }
        try {
            kotlinx.coroutines.coroutineScope {
                launch(Dispatchers.IO) { for (act in acts) act(screen) }
                for (change in changed) {
                    val drawing = withContext(Dispatchers.Default) { screen.draw() } ?: continue
                    val rows = drawing.rows.toInt()
                    if (drawing.anew || lines.size != rows) lines = Array(rows) { emptyList() }
                    for (line in drawing.lines) lines[line.row.toInt()] = line.runs
                    cursor = drawing.cursor
                    background = Color(opaque(drawing.background))
                    isScrolledBack = drawing.scrolledBack > 0u
                    drawn++
                }
            }
        } finally {
            screen.destroy()
        }
    }

    fun act(act: (Screen) -> Unit) {
        acts.trySend(act)
    }

    fun press(key: PhoneKey, shift: Boolean = false) = act { it.press(key, shift) }

    fun type(character: String, control: Boolean = false) =
        act { it.typeCharacter(character, control) }

    fun hasRoomFor(cols: Int, rows: Int, width: Float, height: Int) {
        val wanted = listOf(cols, rows, width.roundToInt(), height)
        if (wanted == room) return
        room = wanted
        val (c, r, w, h) = wanted
        act { it.resize(c.toUShort(), r.toUShort(), w.toUShort(), h.toUShort()) }
    }

    /** How many lines have something, from the top: the cursor counts. */
    internal fun used(): Int {
        val last = lines.indexOfLast { it.isNotEmpty() }
        return maxOf(last, cursor?.row?.toInt() ?: 0) + 1
    }
}

/** The fonts of the terminals, and the size of a cell. */
private class Cells(context: Context, size: Float) {
    val plain = paint(context, "DejaVuSansMono.ttf", size)
    val bold = paint(context, "DejaVuSansMono-Bold.ttf", size)
    val fill = Paint()
    val width = plain.measureText("M")
    private val metrics = plain.fontMetrics
    val height = ceil(metrics.descent - metrics.ascent).toInt()
    val baseline = -metrics.ascent

    private fun paint(context: Context, font: String, size: Float) = Paint().apply {
        isAntiAlias = true
        isSubpixelText = true
        typeface = Typeface.createFromAsset(context.assets, font)
        textSize = size
    }
}

private const val SETTINGS = "gypaete"
private const val TEXT_SIZE = "terminal-text-size"
private const val SMALLEST = 7f
private const val LARGEST = 24f

/** How long the room is still before the terminal takes its size. */
private const val STILL_MS = 120L

@Composable
fun Terminal(state: TerminalState, isTyping: Boolean, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val settings = remember { context.getSharedPreferences(SETTINGS, Context.MODE_PRIVATE) }
    var textSize by remember { mutableFloatStateOf(settings.getFloat(TEXT_SIZE, 12f)) }
    val scale = LocalDensity.current.run { density * fontScale }
    val cells = remember(textSize, scale) { Cells(context, textSize * scale) }
    LaunchedEffect(textSize) {
        delay(500)
        settings.edit().putFloat(TEXT_SIZE, textSize).apply()
    }
    BoxWithConstraints(modifier) {
        val (width, height) = constraints.maxWidth to constraints.maxHeight
        // The keyboard covers the terminal: it does not change its size,
        // which would have the program draw everything again each time.
        LaunchedEffect(width, height, cells, isTyping) {
            if (isTyping) return@LaunchedEffect
            delay(STILL_MS)
            val (cols, rows) = (width / cells.width).toInt() to height / cells.height
            if (cols > 1 && rows > 1) state.hasRoomFor(cols, rows, cells.width, cells.height)
        }
        val current by rememberUpdatedState(cells)
        val left = remember { floatArrayOf(0f) }
        val scrolls = rememberScrollableState { delta ->
            left[0] += delta
            val lines = (left[0] / current.height).toInt()
            if (lines != 0) {
                left[0] -= lines * current.height
                state.act { it.scroll(lines, 1u, 1u) }
            }
            delta
        }
        val pinches = rememberTransformableState { zoom, _, _ ->
            textSize = (textSize * zoom).coerceIn(SMALLEST, LARGEST)
        }
        Canvas(
            Modifier
                .fillMaxSize()
                .scrollable(scrolls, Orientation.Vertical)
                .transformable(pinches, canPan = { false }),
        ) {
            // Read here, so that only the drawing is done again.
            if (state.drawn == 0) return@Canvas
            drawIntoCanvas { canvas ->
                val native = canvas.nativeCanvas
                val whole = state.lines.size * cells.height
                val hidden = (whole - size.height).coerceAtLeast(0f)
                val top = (state.used() * cells.height - size.height).coerceIn(0f, hidden)
                native.save()
                native.clipRect(0f, 0f, size.width, size.height)
                native.translate(0f, -top)
                draw(native, state, cells)
                native.restore()
            }
        }
    }
}

private fun draw(canvas: android.graphics.Canvas, state: TerminalState, cells: Cells) {
    val (width, height) = cells.width to cells.height
    val cursor = state.cursor
    state.lines.forEachIndexed { row, runs ->
        val y = (row * height).toFloat()
        for (run in runs) {
            val background = run.background ?: continue
            cells.fill.color = opaque(background)
            val x = run.col.toInt() * width
            canvas.drawRect(x, y, x + run.cells.toInt() * width, y + height, cells.fill)
        }
        if (cursor != null && cursor.row.toInt() == row) {
            cells.fill.color = opaque(cursor.color)
            val x = cursor.col.toInt() * width
            // Seen through when it covers a letter.
            cells.fill.alpha = if (cursor.block) 110 else 255
            val end = if (cursor.block) x + width else x + width / 6
            canvas.drawRect(x, y, end, y + height, cells.fill)
            cells.fill.alpha = 255
        }
        for (run in runs) write(canvas, run, y + cells.baseline, cells)
    }
}

private fun write(canvas: android.graphics.Canvas, run: Run, y: Float, cells: Cells) {
    val paint = if (run.bold) cells.bold else cells.plain
    paint.color = opaque(run.color)
    paint.textSkewX = if (run.italic) -0.2f else 0f
    paint.isUnderlineText = run.underline
    paint.isStrikeThruText = run.strikeout
    val x = run.col.toInt() * cells.width
    val text = run.text
    // A letter that is not in the font comes from another one, as wide as
    // it likes: each is then put in its own cell.
    if (text.all { it.code < 0x250 } || text.codePointCount(0, text.length) > run.cells.toInt()) {
        canvas.drawText(text, x, y, paint)
        return
    }
    var (at, col) = 0 to 0
    while (at < text.length) {
        val next = text.offsetByCodePoints(at, 1)
        if (text[at] != ' ') canvas.drawText(text, at, next, x + col * cells.width, y, paint)
        at = next
        col++
    }
}
