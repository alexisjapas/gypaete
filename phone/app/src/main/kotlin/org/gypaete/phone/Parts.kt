package org.gypaete.phone

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp

val Rounded = RoundedCornerShape(8.dp)

/** A page with its title, and a way back. */
@Composable
fun Page(
    title: String,
    back: (() -> Unit)?,
    bottom: (@Composable ColumnScope.() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        TopLine(title, back)
        Column(
            Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 18.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
            content = content,
        )
        if (bottom != null) {
            Column(
                Modifier.padding(horizontal = 18.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                content = bottom,
            )
        }
    }
}

@Composable
fun TopLine(
    title: String,
    back: (() -> Unit)?,
    after: @Composable RowScope.() -> Unit = {},
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(end = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (back != null) {
            Box(
                Modifier
                    .size(52.dp)
                    .clip(Rounded)
                    .clickable(role = Role.Button, onClick = back)
                    .semantics { contentDescription = "Back" },
                contentAlignment = Alignment.Center,
            ) {
                Text("‹", style = letters.page, color = stone.title)
            }
        } else {
            Box(Modifier.size(18.dp))
        }
        Text(
            title,
            Modifier.weight(1f),
            style = letters.section,
            color = stone.title,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        after()
    }
}

enum class Kind { Main, Plain, Gold }

/** A button, in the words of the application. */
@Composable
fun Press(
    words: String,
    modifier: Modifier = Modifier,
    kind: Kind = Kind.Plain,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val (background, ink) = when (kind) {
        Kind.Main -> stone.accent to stone.onAccent
        Kind.Gold -> stone.gold to stone.onGold
        Kind.Plain -> stone.raised to stone.text
    }
    Box(
        modifier
            .heightIn(min = 48.dp)
            .alpha(if (enabled) 1f else 0.45f)
            .clip(Rounded)
            .background(background)
            .then(
                if (kind == Kind.Plain) Modifier.border(1.dp, stone.line, Rounded) else Modifier,
            )
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 18.dp, vertical = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(words, style = letters.ours, color = ink)
    }
}

/** Something raised on the stone: what waits is gold. */
@Composable
fun Slab(
    modifier: Modifier = Modifier,
    waits: Boolean = false,
    chosen: Boolean = false,
    onClick: (() -> Unit)? = null,
    padding: PaddingValues = PaddingValues(14.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val edge = when {
        chosen -> BorderStroke(2.dp, stone.accent)
        waits -> BorderStroke(1.dp, stone.washLine)
        else -> BorderStroke(1.dp, stone.line)
    }
    Column(
        modifier
            .fillMaxWidth()
            .clip(Rounded)
            .background(if (waits) stone.wash else stone.raised)
            .border(edge, Rounded)
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(padding),
        verticalArrangement = Arrangement.spacedBy(6.dp),
        content = content,
    )
}

@Composable
fun Dim(words: String, modifier: Modifier = Modifier, color: Color = stone.dim) {
    Text(words, modifier, style = letters.small, color = color)
}

@Composable
fun Section(title: String, modifier: Modifier = Modifier) {
    Text(title, modifier.padding(top = 10.dp), style = letters.section, color = stone.title)
}

/** What an agent wrote, with the little of Markdown that it uses. */
@Composable
fun Prose(text: String, modifier: Modifier = Modifier) {
    val mono = letters.mono
    val blocks = remember(text) { blocksOf(text) }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        for ((rank, block) in blocks.withIndex()) {
            when (block) {
                is Block.Title -> Text(
                    inline(block.text, mono),
                    // Nearer to what it is the title of than to what is before.
                    Modifier.padding(top = if (rank == 0) 0.dp else 12.dp),
                    style = letters.strong,
                    color = stone.text,
                )
                is Block.Words ->
                    Text(inline(block.text, mono), style = letters.body, color = stone.text)
                is Block.Item -> Row(Modifier.padding(start = (block.depth * 14).dp)) {
                    Text(
                        block.sign,
                        Modifier.padding(end = 8.dp),
                        style = letters.body,
                        color = stone.dim,
                    )
                    Text(inline(block.text, mono), style = letters.body, color = stone.text)
                }
                Block.Rule -> Box(Modifier.fillMaxWidth().height(1.dp).background(stone.line))
                is Block.Code -> Box(
                    Modifier
                        .fillMaxWidth()
                        .clip(Rounded)
                        .background(stone.line.copy(alpha = 0.45f))
                        .horizontalScroll(rememberScrollState())
                        .padding(10.dp),
                ) {
                    Text(
                        block.text,
                        style = letters.small.copy(fontFamily = mono, fontSize = 13.sp, lineHeight = 18.sp),
                        color = stone.text,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

private sealed interface Block {
    data class Title(val text: String) : Block

    data class Words(val text: String) : Block

    data class Item(val sign: String, val depth: Int, val text: String) : Block

    data class Code(val text: String) : Block

    data object Rule : Block
}

private val ITEM = Regex("""^(\s*)([-*+]|\d+[.)])\s+(.*)$""")
private val RULE = Regex("""^\s*([-*_])(\s*\1){2,}\s*$""")
private val ROW = Regex("""^\s*\|.*\|\s*$""")
private val UNDER_HEAD = Regex("""^[\s|:-]+$""")
private val TITLE = Regex("""^#{1,6}\s+(.*)$""")

/** A table as text, its columns under each other. */
private fun table(rows: List<String>): String {
    val cells = rows.filterNot(UNDER_HEAD::matches).map { row ->
        row.trim().removeSurrounding("|").replace("\\|", "\u0000").split("|")
            .map { it.trim().replace("\u0000", "|").replace("**", "").replace("`", "") }
    }
    val widths = List(cells.maxOfOrNull { it.size } ?: 0) { column ->
        cells.maxOf { it.getOrElse(column) { "" }.length }
    }
    val lines = cells.map { row ->
        row.mapIndexed { column, cell -> cell.padEnd(widths[column]) }.joinToString("  ").trimEnd()
    }
    val hasHead = rows.getOrNull(1)?.let(UNDER_HEAD::matches) == true
    val rule = widths.joinToString("  ") { "─".repeat(it) }
    return (if (hasHead) lines.take(1) + rule + lines.drop(1) else lines).joinToString("\n")
}

private fun blocksOf(text: String): List<Block> {
    val blocks = mutableListOf<Block>()
    val words = StringBuilder()
    var code: StringBuilder? = null
    val rows = mutableListOf<String>()
    fun ends() {
        if (words.isNotBlank()) blocks += Block.Words(words.trim().toString())
        words.clear()
        if (rows.isNotEmpty()) blocks += Block.Code(table(rows))
        rows.clear()
    }
    for (line in text.lines()) {
        val open = code
        if (line.trimStart().startsWith("```")) {
            ends()
            code = if (open == null) StringBuilder() else null
            if (open != null) blocks += Block.Code(open.trimEnd().toString())
            continue
        }
        if (open != null) {
            open.append(line).append('\n')
            continue
        }
        if (rows.isNotEmpty() && !ROW.matches(line)) ends()
        val title = TITLE.matchEntire(line)
        val item = ITEM.matchEntire(line)
        val last = blocks.lastOrNull()
        when {
            ROW.matches(line) -> {
                if (rows.isEmpty()) ends()
                rows += line
            }
            line.isBlank() -> ends()
            RULE.matches(line) -> {
                ends()
                blocks += Block.Rule
            }
            title != null -> {
                ends()
                blocks += Block.Title(title.groupValues[1])
            }
            item != null -> {
                ends()
                val (indent, sign, rest) = item.destructured
                blocks += Block.Item(if (sign[0].isDigit()) sign else "•", indent.length / 2, rest)
            }
            // A line that goes on with an item.
            words.isEmpty() && line[0].isWhitespace() && last is Block.Item ->
                blocks[blocks.lastIndex] = last.copy(text = last.text + " " + line.trim())
            else -> words.append(line.trim()).append(' ')
        }
    }
    ends()
    code?.let { blocks += Block.Code(it.trimEnd().toString()) }
    return blocks
}

private val INLINE =
    Regex("""`([^`]+)`|\*\*(.+?)\*\*|\[([^\]]+)]\(([^)]*)\)|(?<![\w*])\*([^*\s][^*]*)\*(?![\w*])""")

private fun inline(text: String, mono: FontFamily): AnnotatedString = buildAnnotatedString {
    var from = 0
    for (found in INLINE.findAll(text)) {
        append(text.substring(from, found.range.first))
        val (code, strong, link, _, slanted) = found.destructured
        when {
            code.isNotEmpty() ->
                withStyle(SpanStyle(fontFamily = mono, fontSize = 0.82.em)) { append(code) }
            strong.isNotEmpty() ->
                withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(strong) }
            slanted.isNotEmpty() ->
                withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(slanted) }
            else -> append(link)
        }
        from = found.range.last + 1
    }
    append(text.substring(from))
}

/** The edge and the ground of a box to write in. */
fun Modifier.boxed(edge: BorderStroke, ground: Color): Modifier =
    clip(Rounded).background(ground).border(edge, Rounded).padding(horizontal = 12.dp, vertical = 11.dp)
