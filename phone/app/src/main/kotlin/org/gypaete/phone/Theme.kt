package org.gypaete.phone

import android.content.res.AssetManager
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

/**
 * The colors of the window, in crates/gypaete-desktop/src/theme.rs: purple is
 * for the main action, gold for what waits for the user, blue for what works
 * and green for what is done.
 */
@Immutable
class Stone(
    val isDark: Boolean,
    val background: Color,
    val raised: Color,
    val text: Color,
    val dim: Color,
    val line: Color,
    val accent: Color,
    val onAccent: Color,
    val title: Color,
    val gold: Color,
    val onGold: Color,
    val goldText: Color,
    val wash: Color,
    val washLine: Color,
    val working: Color,
    val done: Color,
    val failed: Color,
    val added: Color,
    val addedWash: Color,
    val removed: Color,
    val removedWash: Color,
)

private val Marble = Stone(
    isDark = false,
    background = Color(0xfffaf7f4),
    raised = Color(0xfffffdfb),
    text = Color(0xff2b1a21),
    dim = Color(0xff6b5860),
    line = Color(0xffdcd2cd),
    accent = Color(0xff7a1e40),
    onAccent = Color(0xfffdf4ef),
    title = Color(0xff7a1e40),
    gold = Color(0xffc2953f),
    onGold = Color(0xff2b1a21),
    goldText = Color(0xff6b4d0c),
    wash = Color(0xfff3e7cc),
    washLine = Color(0xffddbf7c),
    working = Color(0xff355c8a),
    done = Color(0xff35705f),
    failed = Color(0xffa3312e),
    added = Color(0xff2a634f),
    addedWash = Color(0xffe2eee4),
    removed = Color(0xff9a2b29),
    removedWash = Color(0xfff8e2dd),
)

private val Porphyry = Stone(
    isDark = true,
    background = Color(0xff1b1116),
    raised = Color(0xff281a21),
    text = Color(0xffefe4dd),
    dim = Color(0xffad9aa1),
    line = Color(0xff412d37),
    accent = Color(0xff8c2a50),
    onAccent = Color(0xfffff3ee),
    title = Color(0xffe3a3b6),
    gold = Color(0xffd9b162),
    onGold = Color(0xff2b1a21),
    goldText = Color(0xffe2be76),
    wash = Color(0xff38291d),
    washLine = Color(0xff6e5530),
    working = Color(0xff8fb2dc),
    done = Color(0xff82bfa8),
    failed = Color(0xffe58a80),
    added = Color(0xff82bfa8),
    addedWash = Color(0xff192b25),
    removed = Color(0xffe8948a),
    removedWash = Color(0xff3b1b20),
)

/** The writing of the window: its fonts, and small capitals for its words. */
@Immutable
class Letters(assets: AssetManager) {
    private val sans = FontFamily(
        Font("AlegreyaSans-Regular.ttf", assets),
        Font("AlegreyaSans-Italic.ttf", assets, style = FontStyle.Italic),
        Font("AlegreyaSans-Bold.ttf", assets, FontWeight.Bold),
    )
    private val inscription = FontFamily(Font("Marcellus-Regular.ttf", assets))

    /** For what is code in a text. */
    val mono = FontFamily(Font("DejaVuSansMono.ttf", assets))

    val body = TextStyle(fontFamily = sans, fontSize = 18.sp, lineHeight = 24.sp)
    val strong = body.copy(fontWeight = FontWeight.Bold)
    val small = body.copy(fontSize = 15.5.sp, lineHeight = 20.sp)

    /** The words of the application: its buttons, its states. */
    val ours = body.copy(fontFeatureSettings = "smcp")
    val oursSmall = small.copy(fontFeatureSettings = "smcp")

    val page = TextStyle(fontFamily = inscription, fontSize = 28.sp, lineHeight = 34.sp)
    val section = TextStyle(fontFamily = inscription, fontSize = 20.sp, lineHeight = 26.sp)
}

private val LocalStone = staticCompositionLocalOf { Marble }
private val LocalLetters = staticCompositionLocalOf<Letters> { error("outside of the theme") }

val stone: Stone
    @Composable get() = LocalStone.current
val letters: Letters
    @Composable get() = LocalLetters.current

@Composable
fun GypaeteTheme(content: @Composable () -> Unit) {
    val stone = if (isSystemInDarkTheme()) Porphyry else Marble
    val assets = LocalContext.current.assets
    val letters = remember(assets) { Letters(assets) }
    val base = if (stone.isDark) darkColorScheme() else lightColorScheme()
    MaterialTheme(
        colorScheme = base.copy(
            primary = stone.accent,
            onPrimary = stone.onAccent,
            background = stone.background,
            onBackground = stone.text,
            surface = stone.background,
            onSurface = stone.text,
            surfaceContainerHigh = stone.raised,
            onSurfaceVariant = stone.dim,
            outline = stone.line,
            error = stone.failed,
        ),
    ) {
        CompositionLocalProvider(
            LocalStone provides stone,
            LocalLetters provides letters,
            content = content,
        )
    }
}
