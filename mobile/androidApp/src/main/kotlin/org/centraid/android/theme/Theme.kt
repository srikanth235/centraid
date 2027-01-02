package org.centraid.android.theme

import androidx.compose.material3.Typography
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import org.centraid.android.kit.LocalHighTextContrast
import org.centraid.android.kit.LocalReducedMotion
import androidx.compose.foundation.LocalIndication
import org.centraid.android.kit.LocalSchemeColors
import org.centraid.android.kit.Money
import org.centraid.android.kit.PressHighlight
import org.centraid.android.kit.observeHighTextContrast
import org.centraid.android.kit.observeReducedMotion
import org.centraid.android.kit.rememberSchemeColors
import org.centraid.android.R
import org.centraid.design.CentraidTokens
import org.centraid.design.NATIVE_TYPE_FACES
import org.centraid.design.NativeTheme
import java.math.BigDecimal
import java.text.NumberFormat
import java.util.Locale
import kotlin.math.min

/**
 * Material 3 over the GENERATED token table (#1020, D-1020-E6).
 *
 * The mapping from Centraid's roles to Material's slots is hand-written and
 * belongs here; the VALUES are not. `org.centraid.design.CentraidTokens` is
 * emitted by `cargo xtask design` from `design/tokens.toml`, and the gate's
 * `design` step (`cargo xtask design --check`, also run by `mobile-jvm`) is what
 * stops it drifting.
 */
@Composable
public fun CentraidTheme(
    /** THE MEMBER'S APPEARANCE (R-CHROME-7), resolved; the phone's by default. */
    dark: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val tokens = if (dark) CentraidTokens.dark else CentraidTokens.light
    // THE SYSTEM FONT SCALE, CAPPED ONCE (design/behaviour.md § Accessibility). Every `sp` in
    // the tree — ours through [centraidType], Material's own — resolves against
    // THIS density, so the cap is not something a screen can forget. A scale at
    // or under the cap passes through untouched, nonlinear scaling and all; a
    // larger one is read as [MAX_FONT_SCALE]. `density` (pixels per dp) is the
    // display's and is never touched: only the text size is capped. Keyed on both
    // numbers so a changed setting rebuilds it and nothing else does.
    val system = LocalDensity.current
    val density = remember(system.density, system.fontScale) {
        if (system.fontScale <= MAX_FONT_SCALE) system else Density(system.density, MAX_FONT_SCALE)
    }
    // THE TWO OTHER SYSTEM SETTINGS, READ ONCE FOR THE WHOLE TREE (#1185): high-contrast text
    // strengthens the hairlines and the secondary ink ([centraidColor], `Surface`), and animations
    // off turns every animation into a snap ([org.centraid.android.kit.motion]).
    CompositionLocalProvider(
        LocalCentraidTokens provides tokens,
        LocalSchemeColors provides rememberSchemeColors(),
        LocalDensity provides density,
        LocalHighTextContrast provides observeHighTextContrast(),
        LocalReducedMotion provides observeReducedMotion(),
    ) {
        MaterialTheme(
            colorScheme = if (tokens.scheme == "dark") {
                darkColorScheme(
                    primary = tokens.color("accent"),
                    onPrimary = tokens.color("accentText"),
                    // Dialogs, menus and sheets take these; unset they are Material's lavender.
                    surfaceContainerLowest = tokens.color("bgElev"),
                    surfaceContainerLow = tokens.color("bgElev"),
                    surfaceContainer = tokens.color("bgElev"),
                    surfaceContainerHigh = tokens.color("bgElev"),
                    surfaceContainerHighest = tokens.color("bgElev"),
                    background = tokens.color("bg"),
                    surface = tokens.color("bgElev"),
                    onSurface = tokens.color("text"),
                    error = tokens.color("danger"),
                )
            } else {
                lightColorScheme(
                    primary = tokens.color("accent"),
                    onPrimary = tokens.color("accentText"),
                    // Dialogs, menus and sheets take these; unset they are Material's lavender.
                    surfaceContainerLowest = tokens.color("bgElev"),
                    surfaceContainerLow = tokens.color("bgElev"),
                    surfaceContainer = tokens.color("bgElev"),
                    surfaceContainerHigh = tokens.color("bgElev"),
                    surfaceContainerHighest = tokens.color("bgElev"),
                    background = tokens.color("bg"),
                    surface = tokens.color("bgElev"),
                    onSurface = tokens.color("text"),
                    error = tokens.color("danger"),
                )
            },
            typography = CentraidMaterialType,
        ) {
            // MaterialTheme installs its own ripple. Supply the app's press feedback inside it
            // so ordinary cards, menus, swipe rows and grouped controls use the same bounds.
            val reduced = LocalReducedMotion.current
            val highlight = remember(tokens, reduced) {
                PressHighlight(tokens.color("text").copy(alpha = 0.1f), reduced)
            }
            CompositionLocalProvider(LocalIndication provides highlight, content = content)
        }
    }
}

// Material's own slots (menus, bare Text) would otherwise draw Roboto with its wide tracking.
private val CentraidMaterialType: Typography by lazy {
    val base = Typography()
    fun TextStyle.ours() = copy(fontFamily = CentraidSans, letterSpacing = 0.sp)
    Typography(
        displayLarge = base.displayLarge.ours(), displayMedium = base.displayMedium.ours(),
        displaySmall = base.displaySmall.ours(), headlineLarge = base.headlineLarge.ours(),
        headlineMedium = base.headlineMedium.ours(), headlineSmall = base.headlineSmall.ours(),
        titleLarge = base.titleLarge.ours(), titleMedium = base.titleMedium.ours(),
        titleSmall = base.titleSmall.ours(), bodyLarge = base.bodyLarge.ours(),
        bodyMedium = base.bodyMedium.ours(), bodySmall = base.bodySmall.ours(),
        labelLarge = base.labelLarge.ours(), labelMedium = base.labelMedium.ours(),
        labelSmall = base.labelSmall.ours(),
    )
}

/**
 * THE LARGEST FONT SCALE EITHER SHELL DRAWS: iOS follows Dynamic Type up to
 * `DynamicTypeSize.accessibility5`, Android follows the system font scale up to 2.0, the
 * largest the system offers (owner ruling of 8 November; design/behaviour.md
 * § Accessibility). Layouts reflow from `rememberLargestText`; nothing truncates or overlaps.
 */
private const val MAX_FONT_SCALE: Float = 2.0f

/**
 * The roles that hold their size at every font scale. `band` is the only one,
 * and the hold is arithmetic and not preference: invariant 1 caps a band at five
 * destinations plus More, and those six labels come to 338px inside a 358px band
 * at 11 / 15 on a 390-wide phone — a larger face does not fit at any padding.
 */
private val HOLDS_SIZE: Set<String> = setOf("band")

/**
 * The whole emitted table, reachable from any composable.
 *
 * Material's `ColorScheme` carries five of fifty-one roles, and Home needs
 * `bgElev`, `line`, `textFaint`, `skel` and a type rung Material has no slot
 * for at all. Widening the Material mapping to smuggle them through would be a
 * mapping that lies about what a Material slot means, so the table itself is
 * what crosses.
 *
 * `staticCompositionLocalOf`: the theme changes only with the scheme, so a
 * read is not worth recomposition tracking.
 */
public val LocalCentraidTokens: androidx.compose.runtime.ProvidableCompositionLocal<NativeTheme> =
    staticCompositionLocalOf { CentraidTokens.light }

/**
 * WHETHER THE SCREEN IS DRAWN DARK — the scheme in force, which is the
 * member's appearance (R-CHROME-7) and not necessarily the phone's. Read this,
 * never `isSystemInDarkTheme()`, which would answer for the phone alone.
 */
@Composable
@ReadOnlyComposable
public fun centraidDark(): Boolean = LocalCentraidTokens.current.scheme == "dark"

/** A colour role, in force. See [color] for why a missing role is loud. */
@Composable
@ReadOnlyComposable
public fun centraidColor(role: String): Color {
    val tokens = LocalCentraidTokens.current
    // INCREASED CONTRAST (#1185): a hairline or a faint ink takes the next stronger role that exists.
    val shown = if (LocalHighTextContrast.current) STRONGER_ROLE[role] ?: role else role
    return tokens.color(shown)
}

/**
 * The role drawn in place of a role under high-contrast text. Rules and outlines take the faint
 * ink, faint and ghost text the soft ink, soft text the full ink; `textDisabled` is absent on
 * purpose, a disabled control is meant to read as quiet. The iOS twin is `Theme.color`'s
 * `strongerRole`.
 */
private val STRONGER_ROLE: Map<String, String> = mapOf(
    "line" to "textFaint",
    "lineStrong" to "textFaint",
    "textGhost" to "textSoft",
    "textFaint" to "textSoft",
    "textSoft" to "text",
)

/**
 * A TYPE ROLE, WITH ITS OWN LINE HEIGHT.
 *
 * The emitted table carries the line height beside the size because the
 * hand-off specifies both, and a rung rendered at the platform's default
 * leading is a rung at the wrong measure — most visible on the tile bodies,
 * where three stacked lines drift a whole row out of alignment.
 *
 * THE SIZE FOLLOWS THE SYSTEM FONT SCALE, up to the cap [CentraidTheme] puts on
 * it, and the line height scales with it because both are `sp`. A role in
 * [HOLDS_SIZE] — and a call that says `scales = false` — holds instead: the size
 * is given in `dp`, which no font scale touches. The band's ACTIVE half is
 * `control`, a role that scales everywhere else, so a band's call site says
 * `scales = false` for the half it draws.
 */
@Composable
@ReadOnlyComposable
public fun centraidType(role: String, scales: Boolean = true): TextStyle {
    val style = requireNotNull(LocalCentraidTokens.current.type[role]) {
        "no such type role '$role' in the emitted native theme. Roles come from " +
            "design/tokens.toml; regenerate with " +
            "`cargo xtask design`."
    }
    // `Dp.toSp()` against the density in force is the `sp` that draws as that
    // many `dp` whatever the font scale (and its nonlinear curve) is, which is
    // what a held role needs; `size / fontScale` would be wrong off the linear
    // part of the curve.
    val holds = !scales || role in HOLDS_SIZE
    val density = LocalDensity.current
    val fontSize = if (holds) with(density) { style.fontSize.dp.toSp() } else style.fontSize.sp
    val lineHeight = if (holds) with(density) { style.lineHeight.dp.toSp() } else style.lineHeight.sp
    return TextStyle(
        fontFamily = if (style.family == "code") FontFamily.Monospace else CentraidSans,
        fontSize = fontSize,
        lineHeight = lineHeight,
        fontWeight = FontWeight(style.weight),
        // A LINE HEIGHT COMPOSE WOULD OTHERWISE REFUSE TO APPLY TO ONE LINE.
        //
        // By default Compose TRIMS the leading above the first line and below
        // the last, so a single-line `Text` at a 15/22 rung stands at the face's
        // natural height and not at 22 — and a three-line one occupies
        // 22+22+natural rather than 66. Rows that are supposed to sit on a
        // common pitch then do not, which is exactly the defect SwiftUI had on
        // the other shell until `CentraidTypeModifier` was fixed: same class,
        // opposite cause (there the leading was never added, here it is added
        // and then trimmed away).
        //
        // `Trim.None` keeps both halves and `Alignment.Center` splits the
        // surplus evenly above and below, which is what the CSS line box the
        // token is copied from does. `includeFontPadding = false` drops
        // Android's legacy extra padding on top of that — it is a pre-Compose
        // compatibility affordance whose size depends on the FACE, so leaving it
        // on would make Instrument Sans and Roboto measure differently for
        // reasons no token describes.
        lineHeightStyle = LineHeightStyle(
            alignment = LineHeightStyle.Alignment.Center,
            trim = LineHeightStyle.Trim.None,
        ),
        platformStyle = PlatformTextStyle(includeFontPadding = false),
    )
}

/**
 * INSTRUMENT SANS, BUILT ONCE.
 *
 * Every type token says `family: "sans"` and this shell has never drawn it:
 * with no `fontFamily`, Compose renders Roboto, and nothing about that is an
 * error — which is how it went unnoticed for the project's whole life. The
 * files come from `design/fonts`, the one source, copied into
 * `res/font` by `cargo xtask design`.
 *
 * A `val` and not an expression inside [centraidType]: `FontFamily(...)` builds
 * a new instance per call, and a new instance is a new cache key for Compose's
 * font resolver, so a per-call family would re-resolve the face on every
 * recomposition of every label.
 *
 * THE `R.font` IDS CANNOT BE EMITTED — Kotlin has no way to turn the string
 * `"instrument_sans_book"` into an `R` id without reflection. So the emitted
 * [NATIVE_TYPE_FACES] table carries the NAMES and [CentraidSansFaces] is what a
 * reader compares these two references against; a face renamed upstream changes
 * that table and the resource file together, and this file stops compiling.
 *
 * `W400` IS BOUND TO `instrument_sans_book`, WHICH IS A 470, AND THAT IS THE
 * WHOLE POINT. It is a lowering and not a third weight: the ramp says 400, this
 * shell's `FontWeight` says `W400`, and only the bytes behind that rung differ
 * from the web's. The touch step [NativeTheme] already carries scales the glyph
 * without scaling the stroke, so a true 400 reads thin in the hand.
 * Declaring the file at `W400` rather than at some
 * invented `W470` is also what stops Compose from synthesising anything: the
 * resolver is asked for the weight it is handed, and it finds an exact face.
 */
private val CentraidSans: FontFamily = FontFamily(
    Font(R.font.instrument_sans_book, FontWeight.W400),
    Font(R.font.instrument_sans_semibold, FontWeight.W600),
)

/**
 * The emitted resource names this file's `R.font` references stand for.
 *
 * `androidApp` has no unit-test source set, so THE RESOURCE COMPILE IS THE
 * GUARD: `aapt2` fails the build outright if `res/font/instrument_sans_*.ttf`
 * is missing or misnamed, and `R.font.instrument_sans_book` above does not
 * resolve. This value is the readable half — it names the emitted rows so a
 * reader can see which `design/tokens.toml` fact the ids above are bound to.
 */
internal val CentraidSansFaces: Map<Int, String> =
    requireNotNull(NATIVE_TYPE_FACES["sans"]) {
        "the emitted face table has no 'sans' family; regenerate with " +
            "`cargo xtask design`."
    }

/**
 * A role, or a loud failure.
 *
 * `requireNotNull` and not a fallback colour: a role that has been renamed in
 * `design/tokens.toml` and not here would otherwise paint something plausible and
 * wrong, and the emitted `NATIVE_COLOR_ROLES` list is what a test checks this
 * against.
 */
internal fun NativeTheme.color(role: String): Color = Color(
    requireNotNull(colors[role]) {
        "no such colour role '$role' in the emitted native theme. Roles come from " +
            "design/tokens.toml; regenerate with " +
            "`cargo xtask design`."
    },
)

/**
 * MONEY, WITH THE VAULT'S LOCALE AND THE CURRENCY'S OWN EXPONENT.
 *
 * v0's formatter is wrong in two ways at once
 * (the retired TypeScript `format.ts`; census §E8): it divides minor
 * units by 100 UNCONDITIONALLY, so JPY is rendered a hundred times too small
 * and BHD ten times too large, and it calls
 * `new Intl.NumberFormat(undefined, …)` — the HOST's locale — so the same vault
 * renders differently on two devices.
 *
 * Both come from the message rather than from this function: `Money.exponent`
 * is the currency's own minor-unit exponent, from the kit's table through the
 * core, and `Money.locale` is the vault's — or empty, which is the device's.
 * This function reads them and guesses nothing else.
 */
public fun formatMoney(money: Money): String {
    if (money.currency.isEmpty()) return ""
    val exponent = money.exponent
    // AN EMPTY LOCALE IS THE DEVICE'S, as in the Rust formatter and as
    // the retired Tally reads said: "und" was the ROOT locale — no grouping a member
    // recognises and a bare currency sign — so the two shells drew one amount
    // two ways (`contracts/screens/money-render.json`).
    val locale = if (money.locale.isEmpty()) Locale.getDefault() else Locale.forLanguageTag(money.locale)
    // `BigDecimal` and not a `Double`: a currency amount that went through a
    // binary float would be the rounding bug this whole comment is about.
    val amount = BigDecimal(money.minor).movePointLeft(exponent)
    // A CODE ISO 4217 DOES NOT KNOW IS SPELLED, NOT A CRASH. The schema takes
    // any three letters and `Currency.getInstance` throws on one it has never
    // heard of, which took a whole ledger row down with it. The amount beside
    // its own code is what the row actually says — and what iOS draws.
    val currency = runCatching { java.util.Currency.getInstance(money.currency) }.getOrNull()
        ?: return NumberFormat.getNumberInstance(locale).apply {
            minimumFractionDigits = exponent
            maximumFractionDigits = exponent
        }.format(amount) + " " + money.currency
    val format = NumberFormat.getCurrencyInstance(locale).apply {
        this.currency = currency
        minimumFractionDigits = exponent
        maximumFractionDigits = exponent
    }
    return format.format(amount)
}
