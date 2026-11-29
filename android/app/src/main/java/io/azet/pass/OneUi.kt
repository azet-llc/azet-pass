package io.azet.pass

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBackIos
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// The same form as the iPhone app: white cards on a grey page, sign-in steps all white, no borders or shadows, one blue
// for things you press, full-width rounded buttons. Dark: the higher a surface sits, the lighter it is.
data class OneColors(
    val page: Color, val card: Color, val primary: Color, val text: Color, val sub: Color,
    val header: Color, val divider: Color, val onPrimary: Color, val faint: Color,
    val screen: Color, val input: Color, val raised: Color, val soft: Color, val danger: Color, val success: Color, val warn: Color,
)
val LightOne = OneColors(Color(0xFFF2F4F6), Color.White, Color(0xFF3182F6), Color(0xE21B1F26), Color(0x9E1B242D),
    Color(0xC41C1F27), Color(0xFFE9EBED), Color.White, Color(0xFFD7D9DB),
    Color.White, Color(0xFFF6F7F9), Color(0xFFF2F4F6), Color(0xFF36383A), Color(0xFFEF3341), Color(0xFF1F9D6F), Color(0xFFFFBC46))
val DarkOne = OneColors(Color(0xFF101012), Color(0xFF202022), Color(0xFF3182F6), Color(0xE2F6F8FF), Color(0x8CE8EEF6),
    Color(0xBFE7EDF7), Color(0xFF343436), Color.White, Color(0xFF3F4042),
    Color(0xFF171719), Color(0xFF202022), Color(0xFF2B2B2D), Color(0xFFDEDFE2), Color(0xFFDC2E47), Color(0xFF009169), Color(0xFFF29300))
val One = staticCompositionLocalOf { LightOne }

object OneDim {
    val side = 16.dp; val radius = 20.dp; val button = 16.dp; val field = 14.dp; val rowPad = 19.dp; val cardPad = 20.dp; val row = 52.dp; val gap = 20.dp
}

@Composable
fun OneTheme(content: @Composable () -> Unit) {
    val c = if (isSystemInDarkTheme()) DarkOne else LightOne
    CompositionLocalProvider(One provides c) {
        MaterialTheme(
            colorScheme = (if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()).copy(
                primary = c.primary, error = c.danger, background = c.page, surface = c.card, onSurface = c.text, onBackground = c.text, surfaceVariant = c.card),
            typography = Typography(bodyLarge = TextStyle(fontSize = 17.sp), bodyMedium = TextStyle(fontSize = 15.sp)),
            content = content)
    }
}

@Composable fun c() = One.current

/** Page with the app bar: back chevron + title, actions on the right; content scrolls below. */
@Composable
fun OnePage(title: String?, onBack: (() -> Unit)? = null, actions: @Composable RowScope.() -> Unit = {}, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxSize().background(c().page).statusBarsPadding().navigationBarsPadding().imePadding()) {
        Row(Modifier.fillMaxWidth().height(64.dp).padding(start = if (onBack != null) 4.dp else 28.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (onBack != null) IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBackIos, stringResource(R.string.back), tint = c().text, modifier = Modifier.size(22.dp)) }
            if (title != null) Text(title, Modifier.weight(1f).padding(start = if (onBack != null) 6.dp else 0.dp), fontSize = 20.sp, fontWeight = FontWeight.Bold, color = c().text, maxLines = 1)
            else Spacer(Modifier.weight(1f))
            actions()
        }
        Column(Modifier.fillMaxSize(), content = content)
    }
}

@Composable
fun OneCard(modifier: Modifier = Modifier, color: Color = c().card, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.padding(horizontal = OneDim.side).fillMaxWidth().clip(RoundedCornerShape(OneDim.radius)).background(color), content = content)
}

@Composable
fun OneHeader(text: String) {
    Text(text, Modifier.padding(start = OneDim.side + 6.dp, top = 16.dp, bottom = 8.dp), fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = c().header)
}

@Composable
fun OneDivider() { HorizontalDivider(Modifier.padding(horizontal = 16.dp), thickness = 1.dp, color = c().divider) }

/** A row in a rounded group: title, optional grey summary or blue value, optional icon and trailing widget. */
@Composable
fun OneRow(
    title: String, summary: String? = null, value: String? = null, icon: ImageVector? = null, iconTint: Color? = null,
    titleColor: Color? = null, onClick: (() -> Unit)? = null, trailing: @Composable (() -> Unit)? = null,
) {
    Row(Modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
        .heightIn(min = OneDim.row).padding(horizontal = OneDim.rowPad, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) { OneWell { Icon(icon, null, Modifier.size(18.dp), tint = iconTint ?: c().primary) }; Spacer(Modifier.width(14.dp)) }
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 17.sp, fontWeight = FontWeight.Medium, color = titleColor ?: c().text)
            if (summary != null) Text(summary, fontSize = 14.sp, color = c().sub, lineHeight = 18.sp, modifier = Modifier.padding(top = 2.dp))
            if (value != null) Text(value, fontSize = 14.sp, color = c().primary, modifier = Modifier.padding(top = 2.dp))
        }
        if (trailing != null) { Spacer(Modifier.width(12.dp)); trailing() }
    }
}

@Composable
fun OneSwitch(checked: Boolean, onChange: (Boolean) -> Unit) {
    val track = if (checked) c().primary else c().faint
    Box(Modifier.size(width = 34.dp, height = 20.dp).clip(CircleShape).background(track).clickable { onChange(!checked) }.padding(2.dp),
        contentAlignment = if (checked) Alignment.CenterEnd else Alignment.CenterStart) {
        Box(Modifier.size(16.dp).clip(CircleShape).background(Color.White))
    }
}

/** The 40 dp well a row's symbol or a site's first letter sits in. */
@Composable
fun OneWell(size: Dp = 40.dp, content: @Composable BoxScope.() -> Unit) {
    Box(Modifier.size(size).clip(RoundedCornerShape(12.dp)).background(c().raised),
        contentAlignment = Alignment.Center, content = content)
}

/** Text box: label above, underline, no outline. */
@Composable
fun OneField(value: String, onChange: (String) -> Unit, label: String, secret: Boolean = false, keyboard: androidx.compose.foundation.text.KeyboardOptions = androidx.compose.foundation.text.KeyboardOptions.Default,
             singleLine: Boolean = true, trailing: @Composable (() -> Unit)? = null) {
    TextField(value, onChange, Modifier.fillMaxWidth(), label = { Text(label, fontSize = 13.sp) }, singleLine = singleLine, keyboardOptions = keyboard, trailingIcon = trailing,
        visualTransformation = if (secret) androidx.compose.ui.text.input.PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None,
        colors = TextFieldDefaults.colors(focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent, disabledContainerColor = Color.Transparent,
            focusedIndicatorColor = c().primary, unfocusedIndicatorColor = c().divider, focusedLabelColor = c().primary, cursorColor = c().primary))
}
