// Widgets drawn in Sonavelt's own look (pills, chips, sliders, toggles, rows, cards, sheets),
// the touch versions of the ones in main.rs. Hover becomes press; right-click becomes long-press.
package app.sonavelt

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.scale
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

fun fmtTime(s: Double): String { val t = s.coerceAtLeast(0.0).toLong(); return if (t >= 3600) "%d:%02d:%02d".format(t / 3600, t / 60 % 60, t % 60) else "%d:%02d".format(t / 60, t % 60) }

@Composable
fun T(s: String, size: Int, color: Color = TEXT, font: FontFamily = Sans, lines: Int = 1, modifier: Modifier = Modifier) =
    BasicText(s, modifier, TextStyle(fontFamily = font, fontSize = size.sp, color = color, lineHeight = (size * 1.25f).sp, textAlign = TextAlign.Left, textDirection = TextDirection.Content), overflow = TextOverflow.Ellipsis, maxLines = lines)

@Composable
fun Icon(glyph: String, size: Int = 19, color: Color = TEXT2, modifier: Modifier = Modifier) =
    BasicText(glyph, modifier, TextStyle(fontFamily = Phosphor, fontSize = size.sp, color = color, lineHeight = size.sp))

@Composable
fun FillIcon(glyph: String, size: Int, color: Color) =
    BasicText(glyph, style = TextStyle(fontFamily = PhosphorFill, fontSize = size.sp, color = color, lineHeight = size.sp))

/** Favorites get a filled red heart so they stand out on any background; others an outline. */
@Composable
fun Heart(fav: Boolean, size: Int, idle: Color = TEXT2) =
    BasicText(Ic.HEART, style = TextStyle(fontFamily = if (fav) PhosphorFill else Phosphor, fontSize = size.sp, color = if (fav) HEART_RED else idle, lineHeight = size.sp))

/** Click and long-press without the platform ripple: every widget draws its own press state. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun Modifier.tap(source: MutableInteractionSource? = null, onLong: (() -> Unit)? = null, onClick: () -> Unit): Modifier {
    val haptic = LocalHapticFeedback.current
    return combinedClickable(source ?: remember { MutableInteractionSource() }, null, onLongClick = onLong?.let { { haptic.performHapticFeedback(HapticFeedbackType.LongPress); it() } }, onClick = onClick)
}

/** Looks a song up as soon as a finger rests on it, so it starts sooner when the tap ends. */
@Composable
private fun WarmOnPress(app: AppState, t: Track, source: MutableInteractionSource) {
    val down by source.collectIsPressedAsState()
    LaunchedEffect(down) { if (down) app.warmUp(listOf(t), heads = 0) }
}

/** Pressed, eased over about 0.15 s, like the desktop's hover. */
@Composable
fun pressed(source: MutableInteractionSource): Float {
    val p by source.collectIsPressedAsState()
    return animateFloatAsState(if (p) 1f else 0f, tween(150), label = "press").value
}

@Composable
fun Pill(label: String, fill: Color, color: Color, icon: String? = null, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Row(
        modifier.height(44.dp).scale(1f - 0.03f * h).clip(RoundedCornerShape(10.dp)).background(fill).background(white((16 * h).toInt())).tap(src, onClick = onClick).padding(horizontal = 20.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
    ) {
        icon?.let { Icon(it, 16, color) }
        T(label, 15, color, SemiBold)
    }
}

@Composable
fun Chip(label: String, selected: Boolean, icon: String? = null, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(
        Modifier.height(36.dp).clip(RoundedCornerShape(18.dp)).background(if (selected) TEXT else white((10 + 14 * h).toInt()))
            .border(1.dp, if (selected) TEXT else HAIR, RoundedCornerShape(18.dp)).tap(src, onClick = onClick).padding(horizontal = 16.dp),
        contentAlignment = Alignment.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            T(label, 14, if (selected) INK else TEXT)
            icon?.let { Icon(it, 13, if (selected) INK else TEXT2) }
        }
    }
}

@Composable
fun IconBtn(glyph: String, active: Color? = null, size: Dp = 40.dp, iconSize: Int = 19, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(Modifier.size(size).clip(CircleShape).background(white((18 * h).toInt())).tap(src, onClick = onClick), contentAlignment = Alignment.Center) {
        Icon(glyph, (iconSize * (1 - 0.06f * h)).toInt(), active ?: lerp(TEXT2, TEXT, h))
    }
}

@Composable
fun HeartBtn(fav: Boolean, size: Int = 19, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    // a small pop when it turns red
    val pop by animateFloatAsState(if (fav) 1f else 0f, tween(200), label = "pop")
    Box(Modifier.size(40.dp).clip(CircleShape).background(white((18 * h).toInt())).tap(src, onClick = onClick), contentAlignment = Alignment.Center) {
        Box(Modifier.scale(1f + 0.25f * kotlin.math.sin(pop * Math.PI.toFloat()))) { Heart(fav, size, lerp(TEXT2, TEXT, h)) }
    }
}

/** The big round play button; a spinning arc while the first audio is on its way. */
@Composable
fun PlayBtn(playing: Boolean, loading: Boolean, size: Dp = 56.dp, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(Modifier.size(size).scale(1f - 0.05f * h).clip(CircleShape).background(TEXT).tap(src, onClick = onClick), contentAlignment = Alignment.Center) {
        if (loading) {
            val t by produceState(0f) { while (true) withFrameNanos { value = it / 1e9f } }
            Canvas(Modifier.size(size * 0.4f)) {
                drawArc(INK, t * 290f, 250f, false, style = androidx.compose.ui.graphics.drawscope.Stroke(2.dp.toPx()))
            }
        } else {
            PlayMark(playing, size * 0.38f, INK)
        }
    }
}

/** Thin slider. Reports while dragging if `live`, otherwise only when let go (seeking restarts the decoder). */
@Composable
fun Slider(value: Float, accent: Color, modifier: Modifier = Modifier, live: Boolean = false, onChange: (Float) -> Unit) {
    var drag by remember { mutableStateOf<Float?>(null) }
    val h by animateFloatAsState(if (drag != null) 1f else 0f, tween(150), label = "slider")
    Canvas(
        modifier.height(28.dp).fillMaxWidth()
            .pointerInput(Unit) { detectTapGestures { onChange((it.x / size.width).coerceIn(0f, 1f)) } }
            .pointerInput(live) {
                detectDragGestures(
                    onDragStart = { drag = (it.x / size.width).coerceIn(0f, 1f) },
                    onDragEnd = { drag?.let(onChange); drag = null },
                    onDragCancel = { drag = null },
                ) { change, _ -> drag = (change.position.x / size.width).coerceIn(0f, 1f); if (live) drag?.let(onChange) }
            },
    ) {
        val shown = drag ?: value.coerceIn(0f, 1f)
        val th = (3 + 2 * h).dp.toPx()
        val y = size.height / 2
        drawRoundRect(white(34), Offset(0f, y - th / 2), Size(size.width, th), CornerRadius(th))
        drawRoundRect(accent, Offset(0f, y - th / 2), Size(size.width * shown, th), CornerRadius(th))
        drawCircle(TEXT, (4 + 3 * h).dp.toPx(), Offset(size.width * shown, y))
    }
}

@Composable
fun Toggle(on: Boolean, onClick: () -> Unit) {
    val t by animateFloatAsState(if (on) 1f else 0f, tween(180), label = "toggle")
    Box(Modifier.size(48.dp, 28.dp).clip(RoundedCornerShape(14.dp)).background(lerp(white(40), TEXT, t)).tap(onClick = onClick)) {
        Box(Modifier.offset(x = (4 + 20 * t).dp, y = 4.dp).size(20.dp).clip(CircleShape).background(lerp(TEXT, INK, t)))
    }
}

@Composable
fun <T> Segmented(value: T, options: List<Pair<T, String>>, onPick: (T) -> Unit) {
    Row(Modifier.clip(RoundedCornerShape(10.dp)).background(white(18)).padding(4.dp)) {
        for ((v, label) in options) {
            val sel by animateFloatAsState(if (v == value) 1f else 0f, tween(180), label = "seg")
            Box(Modifier.height(32.dp).clip(RoundedCornerShape(6.dp)).background(TEXT.copy(alpha = TEXT.alpha * sel)).tap { onPick(v) }.padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                T(label, 14, lerp(TEXT, INK, sel))
            }
        }
    }
}

@Composable
fun Swatch(label: String, dot: Color, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.height(36.dp).clip(RoundedCornerShape(8.dp)).background(white(18)).then(if (selected) Modifier.border(1.5.dp, TEXT, RoundedCornerShape(8.dp)) else Modifier)
            .tap(onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(Modifier.size(12.dp).clip(CircleShape).background(dot))
        T(label, 14, if (selected) TEXT else TEXT2)
    }
}

@Composable
fun Input(value: String, hint: String, onChange: (String) -> Unit, modifier: Modifier = Modifier, size: Int = 16, icon: String? = Ic.MAGNIFYING_GLASS, ime: ImeAction = ImeAction.Search, secret: Boolean = false, hidden: Boolean = false, action: (@Composable () -> Unit)? = null, onGo: () -> Unit = {}) {
    BasicTextField(
        value, onChange, modifier, singleLine = true,
        textStyle = TextStyle(fontFamily = Sans, fontSize = size.sp, color = TEXT),
        cursorBrush = SolidColor(TEXT),
        // a secret gets no suggestions, and the keyboard doesn't learn it
        keyboardOptions = if (secret) KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false, imeAction = ime) else KeyboardOptions(imeAction = ime),
        keyboardActions = KeyboardActions(onAny = { if (ime == ImeAction.Next) defaultKeyboardAction(ime) else onGo() }),
        visualTransformation = if (hidden) PasswordVisualTransformation() else VisualTransformation.None,
        decorationBox = { inner ->
            Row(Modifier.clip(RoundedCornerShape(10.dp)).background(white(16))
                .padding(start = 14.dp, end = if (action == null) 14.dp else 6.dp).then(if (action == null) Modifier.padding(vertical = (size * 0.7f).dp) else Modifier.height(48.dp)), verticalAlignment = Alignment.CenterVertically) {
                icon?.let { Icon(it, size, MUTED); Spacer(Modifier.width(10.dp)) }
                Box(Modifier.weight(1f)) { if (value.isEmpty()) T(hint, size, MUTED); inner() }
                if (action != null) action() else if (value.isNotEmpty()) Icon(Ic.X, size - 2, MUTED, Modifier.tap { onChange("") })
            }
        },
    )
}

/** A small button at the end of an `Input`. */
@Composable
fun FieldAction(label: String, fill: Color, color: Color, onClick: () -> Unit) =
    Box(Modifier.height(36.dp).clip(RoundedCornerShape(7.dp)).background(fill).tap(onClick = onClick).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) { T(label, 14, color, SemiBold) }

@Composable
fun Header(title: String, meta: String? = null) = Column(Modifier.padding(bottom = 20.dp)) {
    T(title, 34, TEXT, SemiBold)
    meta?.takeIf { it.isNotEmpty() }?.let { T(it, 14, TEXT2, lines = 2, modifier = Modifier.padding(top = 2.dp)) }
}

/** A track's artwork, faded in when it arrives; a plain tile while it loads, the drawn cover only when
 *  there is none to be had. `circle` for an artist's photo. */
@Composable
fun ArtImage(t: Track, radius: Int, modifier: Modifier = Modifier, size: Int = ArtCache.THUMB, circle: Boolean = false) {
    val load = rememberArtLoad(t, size)
    val art = load.art
    val shape = if (circle) CircleShape else RoundedCornerShape(radius.dp)
    // ready when the page opened: shown at once; otherwise it fades in
    val fade = remember(t.key) { Animatable(if (art != null) 1f else 0f) }
    LaunchedEffect(t.key, art != null) { if (art != null) fade.animateTo(1f, tween(260)) }
    when {
        art == null && load.failed && t.isRadio -> StationCover(t.key, t.title, radius, modifier)
        art == null && load.failed && t.isPicture && circle -> Box(modifier.clip(shape).background(white(10)), contentAlignment = Alignment.Center) { Icon(Ic.USER, 28, MUTED) }
        art == null && load.failed -> FallbackCover(t.key, t.title, radius, modifier)
        art == null -> Box(modifier.clip(shape).background(white(10)))
        // a tiny favicon stretched looks smeared: center it on a tile of its own color
        art.small && !circle -> Box(modifier.clip(shape).background(art.grid[5].copy(alpha = 0.6f).compositeOver(INK)).graphicsLayer { alpha = fade.value }, contentAlignment = Alignment.Center) {
            Image(art.img, null, Modifier.fillMaxSize(0.42f).clip(RoundedCornerShape((radius * 0.6f).dp)), contentScale = ContentScale.Fit, filterQuality = FilterQuality.Medium)
        }
        else -> Box(modifier.clip(shape).background(white(10))) {
            Image(art.img, null, Modifier.fillMaxSize().graphicsLayer { alpha = fade.value }, contentScale = ContentScale.Crop, filterQuality = FilterQuality.Medium)
        }
    }
}

/** Your picture, notifications (in YouTube mode, search) and Settings, at the top right of each tab's page. */
@Composable
fun TopButtons(app: AppState) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        if (app.onVideos) IconBtn(Ic.MAGNIFYING_GLASS, TEXT) { app.go(View.VideoSearch) }
        else Box(Modifier.mark(app, "bell")) {
            IconBtn(Ic.BELL) { app.openNotices() }
            if (app.unread) Box(Modifier.align(Alignment.TopEnd).padding(top = 9.dp, end = 9.dp).size(8.dp).clip(CircleShape).background(app.accent))
        }
        Box(Modifier.mark(app, "settings")) {
            IconBtn(Ic.GEAR_SIX, if (app.update is Update.Available) app.accent else null) { app.go(View.Settings) }
        }
        Avatar(app, 32.dp) { app.go(View.SettingsCat(Category.Profile)) }
    }
}

/** Your profile picture in a circle, or a person mark until you pick one. */
@Composable
fun Avatar(app: AppState, size: Dp, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(Modifier.size(size + 8.dp).tap(src, onClick = onClick), contentAlignment = Alignment.Center) {
        Box(Modifier.size(size).scale(1f - 0.05f * h).clip(CircleShape).background(white(22)).border(1.dp, HAIR, CircleShape), contentAlignment = Alignment.Center) {
            app.avatar?.let { Image(it, "Your picture", Modifier.fillMaxSize(), contentScale = ContentScale.Crop) } ?: Icon(Ic.USER, (size.value * 0.5f).toInt(), TEXT2)
        }
    }
}

/** A page title under the top row, for each tab's own page. */
@Composable
fun TabHeader(app: AppState, title: String, meta: String? = null) = Column {
    TopRow(app)
    Header(title, meta)
}

/** The name with the button between Music and YouTube, and the top buttons across from it. */
@Composable
fun TopRow(app: AppState) = Row(Modifier.fillMaxWidth().padding(bottom = 16.dp), verticalAlignment = Alignment.CenterVertically) {
    LogoMark(Modifier.size(28.dp))
    T("Sonavelt", 19, TEXT, SemiBold, modifier = Modifier.padding(start = 8.dp, end = 8.dp))
    if (app.lib.settings.run { music && youtube }) ModeButton(app)
    Spacer(Modifier.weight(1f))
    TopButtons(app)
}

/** Shows the side you're on; pressed, it goes to the other and its icon turns into that one's. */
@Composable
private fun ModeButton(app: AppState) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    // the page around it is a new one after the switch, so the change is picked up from when that was
    val t = remember { Animatable(if (System.nanoTime() - app.swapped < 300_000_000) 0f else 1f) }
    LaunchedEffect(Unit) { t.animateTo(1f, tween(280)) }
    LaunchedEffect(app.lib.settings.sides) { app.hintSwitch() }
    val music = app.onVideos != t.value > 0.5f
    Box(
        Modifier.mark(app, "sides").size(40.dp, 36.dp).clip(RoundedCornerShape(10.dp)).background(white((18 * h).toInt())).tap(src) { app.side(!app.onVideos) }
            .semantics { contentDescription = if (app.onVideos) "Switch to Music" else "Switch to YouTube" },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.graphicsLayer { val k = kotlin.math.abs(2 * t.value - 1); scaleX = k; scaleY = k }) { FillIcon(if (music) Ic.MUSIC_NOTES else Ic.YOUTUBE_LOGO, if (music) 18 else 21, if (music) TEXT else VIDEO_RED) }
    }
}

/** Records where this sits on screen, for the tour to light it up. */
fun Modifier.mark(app: AppState, name: String) = onGloballyPositioned { app.marks[name] = it.boundsInRoot() }

/** The cover of Favorites: a heart on the desktop's deep red. */
@Composable
fun FavoritesCover(radius: Int, heart: Int, modifier: Modifier) =
    Box(modifier.clip(RoundedCornerShape(radius.dp)).background(FAVORITES_TILE), contentAlignment = Alignment.Center) { FillIcon(Ic.HEART, heart, TEXT) }

/** A collection page's opening: its cover (round for an artist) and, beside it, what it is and its name. */
@Composable
fun CoverHeader(app: AppState, covers: List<Track>, kind: String, title: String, meta: String, round: Boolean = false, cover: (@Composable () -> Unit)? = null) {
    // a grey square with an icon in it reads as a missing picture: without art, the plain page title
    if (covers.isEmpty() && cover == null) return Header(title, meta)
    BoxWithConstraints(Modifier.fillMaxWidth().padding(bottom = 20.dp)) {
        val side = (maxWidth * 0.4f).coerceIn(120.dp, 200.dp)
        Row(verticalAlignment = Alignment.Bottom) {
            Box(Modifier.size(side).shadow(18.dp, if (round) CircleShape else RoundedCornerShape(12.dp), ambientColor = black(140), spotColor = black(140))) {
                if (cover != null) cover() else if (round || covers.size < 4) ArtImage(covers[0], 12, Modifier.fillMaxSize(), ArtCache.CARD, round) else Collage(covers)
            }
            Column(Modifier.weight(1f).padding(start = 16.dp)) {
                T(kind, 13, TEXT2)
                // the name as large as fits beside the cover, down to a page title's size
                val size = when { title.length <= 10 -> 34; title.length <= 22 -> 28; else -> 24 }
                T(title, size, TEXT, SemiBold, lines = 3)
                Spacer(Modifier.height(4.dp))
                if (!meta.startsWith("0 ")) T(meta, 14, TEXT2, lines = 2)
            }
        }
    }
}

/** The round Play of a collection page. */
@Composable
fun RoundPlay(color: Color, size: Dp = 52.dp, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(Modifier.size(size).scale(1f - 0.05f * h).clip(CircleShape).background(color).tap(src, onClick = onClick), contentAlignment = Alignment.Center) {
        PlayMark(false, size * 0.38f, INK)
    }
}

/** On air: a dot sending out two arcs each side, which swell with the music while the station plays. */
@Composable
fun OnAir(level: Float, playing: Boolean, color: Color, modifier: Modifier = Modifier) = Canvas(modifier.size(20.dp, 14.dp)) {
    val l = if (playing) level.coerceIn(0f, 1f) else 0f
    val c = center
    drawCircle(if (playing) color else color.copy(alpha = color.alpha * 0.6f), 2.5.dp.toPx(), c)
    for ((r, a) in listOf(5.5f to 0.45f + 0.55f * l, 9f to 0.12f + 0.88f * l * l)) {
        val alpha = if (playing) a else 0.25f * a
        val rr = r.dp.toPx()
        for (start in listOf(-46f, 134f)) {
            drawArc(color.copy(alpha = color.alpha * alpha), start, 92f, false, Offset(c.x - rr, c.y - rr), Size(2 * rr, 2 * rr), style = androidx.compose.ui.graphics.drawscope.Stroke(1.5.dp.toPx()))
        }
    }
}

private fun Color.compositeOver(bg: Color) = Color(red * alpha + bg.red * (1 - alpha), green * alpha + bg.green * (1 - alpha), blue * alpha + bg.blue * (1 - alpha))

/** Seconds into the song, refreshed while shown. */
@Composable
fun rememberPosition(app: AppState, everyMs: Long = 250): Double {
    val p by produceState(app.position(), app.current) { while (true) { value = app.position(); delay(everyMs) } }
    return p
}

/** The three bouncing bars of the playing song. */
@Composable
fun EqMark(app: AppState, modifier: Modifier = Modifier) {
    val t by produceState(0f) { while (true) withFrameNanos { value = it / 1e9f } }
    Canvas(modifier.size(20.dp)) { eqBars(center, t, app.level, app.playing, app.accent) }
}

const val ROW_H = 64

/** One song in a list: its cover from the page's margin (the playing bars over it), title and artist, heart and length.
 *  Holding it opens its menu. */
@Composable
fun TrackRow(app: AppState, list: List<Track>, i: Int, view: View, current: Boolean, removable: Boolean, suggested: Boolean = false, longMenu: Boolean = true) {
    val t = list[i]
    val (title, artist) = shown(t)
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    WarmOnPress(app, t, src)
    val away = app.offline && !t.isRadio && remember(t.key, app.downloads.has(t)) { !app.playsOffline(t) }
    val openMenu = { app.menu = TrackMenu(list, i, view, removable, suggested, null) }
    Row(
        Modifier.bleed(8.dp).height(ROW_H.dp).alpha(if (away) 0.4f else 1f).clip(RoundedCornerShape(12.dp)).background(if (current) SELECTED else white((13 * h).toInt()))
            // in the queue a hold picks the song up; let go without moving it, and this tap still arrives
            .tap(src, onLong = openMenu.takeIf { longMenu }) { if (app.queueDrag != null) openMenu() else app.apply(RowAct.Play(i), list, view) }.padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(48.dp).clip(RoundedCornerShape(8.dp)), contentAlignment = Alignment.Center) {
            ArtImage(t, 8, Modifier.fillMaxSize())
            if (current) Box(Modifier.fillMaxSize().background(black(150)), contentAlignment = Alignment.Center) { EqMark(app) }
        }
        Column(Modifier.weight(1f).padding(start = 14.dp, end = 12.dp)) {
            T(title, 16, if (current) app.accent else TEXT, SemiBold)
            Row(Modifier.padding(top = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (app.downloads.has(t)) FillIcon(Ic.ARROW_CIRCLE_DOWN, 13, MUTED)
                T(artist, 13, TEXT2)
            }
        }
        if (app.lib.isFav(t)) Box(Modifier.size(36.dp).tap { app.apply(RowAct.Fav(i), list, view) }, contentAlignment = Alignment.Center) { Heart(true, 16) }
        // one width for most lengths, so the hearts line up
        t.duration?.let { Box(Modifier.widthIn(min = 32.dp), contentAlignment = Alignment.CenterEnd) { T(fmtTime(it), 13, MUTED) } }
    }
}

/** One artwork card: the cover (16:9 for YouTube videos, square otherwise), title and artist under it. */
@Composable
fun TrackCard(app: AppState, list: List<Track>, i: Int, view: View, wide: Boolean, modifier: Modifier = Modifier, why: String? = null, suggested: Boolean = false) {
    val t = list[i]
    val (title, artist) = shown(t)
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    WarmOnPress(app, t, src)
    val current = app.current?.src == t.src
    val fav = app.lib.isFav(t)
    Column(modifier.tap(src, onLong = { app.menu = TrackMenu(list, i, view, false, suggested, why) }) { app.apply(RowAct.Play(i), list, view) }) {
        Box(Modifier.fillMaxWidth().aspectRatio(if (wide) 16 / 9f else 1f).scale(1f - 0.02f * h)) {
            ArtImage(t, 14, Modifier.fillMaxSize(), if (wide) ArtCache.HI else ArtCache.CARD)
            if (h > 0f) Box(Modifier.fillMaxSize().clip(RoundedCornerShape(14.dp)).background(black((70 * h).toInt())))
            if (current) {
                Box(Modifier.fillMaxSize().border(2.dp, app.accent, RoundedCornerShape(14.dp)))
                Box(Modifier.padding(10.dp).size(28.dp, 24.dp).clip(RoundedCornerShape(8.dp)).background(black(170)), contentAlignment = Alignment.Center) { EqMark(app) }
            }
            t.duration?.let { d ->
                Box(Modifier.align(Alignment.BottomStart).padding(10.dp).clip(RoundedCornerShape(6.dp)).background(black(170)).padding(horizontal = 5.dp, vertical = 2.dp)) {
                    T(fmtTime(d), 11, TEXT, Mono)
                }
            }
            if (fav) Box(Modifier.align(Alignment.TopEnd).padding(8.dp).size(32.dp).clip(CircleShape).background(black(150)).tap { app.toggleFav(t) }, contentAlignment = Alignment.Center) {
                Heart(true, 16)
            }
        }
        Spacer(Modifier.height(10.dp))
        T(title, 15, if (current) app.accent else TEXT, SemiBold)
        T(artist, 13, TEXT2)
    }
}

/** A sheet that slides up over a dimmed page; tapping outside or pulling it down closes it, unless `onDismiss` is null. */
@Composable
fun Sheet(onDismiss: (() -> Unit)?, content: @Composable () -> Unit) {
    // how much of it is still below the edge: 1 before it opens
    val away = remember { Animatable(1f) }
    val pull = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) { away.animateTo(0f, tween(320, easing = EaseOut)) }
    fun close() { onDismiss?.let { done -> scope.launch { away.animateTo(1f, tween(180)); done() } } }
    Box(Modifier.fillMaxSize().drawBehind { drawRect(black((140 * (1 - away.value)).toInt())) }.tap { close() }, contentAlignment = Alignment.BottomCenter) {
        Column(
            Modifier.fillMaxWidth().widthIn(max = 640.dp).graphicsLayer { translationY = away.value * size.height + pull.value }
                .clip(RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp)).background(MENU)
                .border(1.dp, HAIR, RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp)).tap {}
                .pointerInput(onDismiss == null) {
                    if (onDismiss == null) return@pointerInput
                    val back = { scope.launch { pull.animateTo(0f, tween(220, easing = EaseOut)) } }
                    detectVerticalDragGestures(onDragEnd = { if (pull.value > 80.dp.toPx()) close() else back() }, onDragCancel = { back() }) { _, dy ->
                        scope.launch { pull.snapTo((pull.value + dy).coerceAtLeast(0f)) }
                    }
                }
                .padding(horizontal = 20.dp, vertical = 16.dp).navigationBarsPadding().imePadding(),
        ) {
            Box(Modifier.align(Alignment.CenterHorizontally).size(36.dp, 4.dp).clip(CircleShape).background(white(40)))
            Spacer(Modifier.height(12.dp))
            content()
        }
    }
}

/** Over the playlists a song can go to: a name here makes a new one. */
@Composable
fun NewListField(onName: (String) -> Unit) {
    var name by remember { mutableStateOf("") }
    Input(name, "New playlist", { name = it }, Modifier.fillMaxWidth().padding(vertical = 8.dp), 15, Ic.PLUS) { name.trim().takeIf { it.isNotEmpty() }?.let(onName) }
}

/** One line in a sheet's menu. */
@Composable
fun MenuItem(glyph: String, label: String, color: Color = TEXT, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Row(
        Modifier.fillMaxWidth().height(48.dp).clip(RoundedCornerShape(10.dp)).background(white((14 * h).toInt())).tap(src, onClick = onClick).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Icon(glyph, 18, TEXT2)
        T(label, 15, color)
    }
}
