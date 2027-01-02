package org.centraid.android.kit

import org.centraid.android.theme.centraidDark
import org.centraid.android.theme.centraidColor
import androidx.core.view.WindowCompat
import androidx.compose.ui.window.DialogWindowProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.platform.LocalView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.geometry.Offset
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.runtime.key
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellPreviewClosed
import centraid.core.v1.ShellPreviewFile
import centraid.core.v1.ShellPreviewKind
import centraid.core.v1.ShellShowSealedFile
import android.content.Context
import android.os.Build
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal sealed interface PreviewView {
    data class Media(val audioOnly: Boolean) : PreviewView
    data class Office(val preview: OfficeText?) : PreviewView
    data class Pages(val count: Int) : PreviewView
    data class Picture(val width: Int, val height: Int) : PreviewView
    data class Written(val text: String, val cut: Boolean) : PreviewView
    data class Message(val words: String) : PreviewView
}

internal fun fitSampleSize(width: Int, height: Int, boxWidth: Int, boxHeight: Int): Int {
    if (width <= 0 || height <= 0 || boxWidth <= 0 || boxHeight <= 0) return 1
    val widthBound = width.toLong() * boxHeight >= height.toLong() * boxWidth
    val drawnWidth = if (widthBound) boxWidth.toLong() else width.toLong() * boxHeight / height
    val drawnHeight = if (widthBound) height.toLong() * boxWidth / width else boxHeight.toLong()
    var sample = 1
    while (width / (sample * 2L) >= drawnWidth && height / (sample * 2L) >= drawnHeight) sample *= 2
    return sample
}

// The longest side is held to [maxSide] so a very tall page cannot allocate an unbounded bitmap.
internal fun pdfPageScale(pageWidth: Int, pageHeight: Int, targetWidth: Int, maxSide: Int = 4096): Float {
    if (pageWidth <= 0 || pageHeight <= 0 || targetWidth <= 0) return 1f
    return minOf(targetWidth.toFloat() / pageWidth, maxSide.toFloat() / maxOf(pageWidth, pageHeight))
}

private const val WRITTEN_LIMIT_BYTES = 256 * 1024

internal fun readWrittenText(file: File, limit: Int): Pair<String, Boolean> =
    readWrittenText(PreviewSource.OnDisk(file), limit)

internal fun readWrittenText(source: PreviewSource, limit: Int): Pair<String, Boolean> {
    val bytes = ByteArray(limit)
    var filled = 0
    var cut = false
    source.stream().use { input ->
        while (filled < limit) {
            val read = input.read(bytes, filled, limit - filled)
            if (read < 0) break
            filled += read
        }
        cut = filled == limit && input.read() >= 0
    }
    val out = java.nio.CharBuffer.allocate(limit)
    Charsets.UTF_8.newDecoder()
        .onMalformedInput(java.nio.charset.CodingErrorAction.REPLACE)
        .decode(java.nio.ByteBuffer.wrap(bytes, 0, filled), out, !cut)
    out.flip()
    return out.toString() to cut
}

private fun previewView(file: File, kind: ShellPreviewKind, type: String): PreviewView? {
    if (!file.isFile || !file.canRead()) return null
    val source = PreviewSource.OnDisk(file)
    return when (kind) {
        ShellPreviewKind.SHELL_PREVIEW_KIND_PDF -> pagesView(source)
        ShellPreviewKind.SHELL_PREVIEW_KIND_IMAGE -> pictureView(source)
        ShellPreviewKind.SHELL_PREVIEW_KIND_TEXT -> writtenView(source, WRITTEN_LIMIT_BYTES)
        ShellPreviewKind.SHELL_PREVIEW_KIND_AUDIO -> PreviewView.Media(audioOnly = true)
        ShellPreviewKind.SHELL_PREVIEW_KIND_VIDEO -> PreviewView.Media(audioOnly = false)
        ShellPreviewKind.SHELL_PREVIEW_KIND_OFFICE -> PreviewView.Office(readOfficeText(file, type))
        ShellPreviewKind.SHELL_PREVIEW_KIND_UNSPECIFIED,
        ShellPreviewKind.SHELL_PREVIEW_KIND_UNSUPPORTED -> PreviewView.Message(KitWords.VIEWER_CANT_DRAW)
    }
}

private fun pagesView(source: PreviewSource): PreviewView =
    pdfPageCount(source).takeIf { it > 0 }?.let(PreviewView::Pages) ?: PreviewView.Message(KitWords.VIEWER_UNREADABLE)

private fun pictureView(source: PreviewSource): PreviewView =
    imageBounds(source)?.let { (width, height) -> PreviewView.Picture(width, height) }
        ?: PreviewView.Message(KitWords.VIEWER_UNREADABLE)

private fun writtenView(source: PreviewSource, limit: Int): PreviewView =
    runCatching { readWrittenText(source, limit) }.getOrNull()
        ?.let { (text, cut) -> PreviewView.Written(text, cut) } ?: PreviewView.Message(KitWords.VIEWER_UNREADABLE)

private fun sealedView(source: PreviewSource, kind: ShellPreviewKind, bytes: Int): PreviewView = when (kind) {
    ShellPreviewKind.SHELL_PREVIEW_KIND_PDF ->
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) PreviewView.Message(KitWords.VIEWER_CANT_DRAW) else pagesView(source)
    ShellPreviewKind.SHELL_PREVIEW_KIND_IMAGE -> pictureView(source)
    ShellPreviewKind.SHELL_PREVIEW_KIND_TEXT -> writtenView(source, bytes.coerceAtLeast(1))
    else -> PreviewView.Message(KitWords.VIEWER_CANT_DRAW)
}

internal class DocumentPreviewDoor {
    private class Showing(
        val file: ShellPreviewFile,
        val source: PreviewSource,
        val view: PreviewView,
        val closed: CompletableDeferred<Boolean>,
    ) {
        val sealed get() = source is PreviewSource.Sealed
    }

    private var showing by mutableStateOf<Showing?>(null)

    private var background = false
    private var generation = 0L
    var onShare: (ShellPreviewFile) -> Unit = {}

    fun setBackground(value: Boolean) {
        background = value
        if (!value) return
        generation += 1
        val current = showing ?: return
        if (current.view is PreviewView.Media || current.sealed) {
            showing = null
            current.closed.complete(false)
        }
    }

    /** Locker's wall is up: nothing from Locker stays open. */
    fun lock() {
        val current = showing?.takeIf { it.sealed } ?: return
        showing = null
        current.closed.complete(false)
    }

    suspend fun show(context: Context, file: ShellShowSealedFile): ShellEffectResult {
        val request = ++generation
        val source = PreviewSource.Sealed(context, file.data_)
        val view = withContext(Dispatchers.IO) { sealedView(source, file.kind, file.data_.size) }
        if (background || request != generation) {
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
        }
        val named = ShellPreviewFile(name = file.name, media_type = file.media_type, kind = file.kind)
        shown(Showing(named, source, view, CompletableDeferred()))
        return ShellEffectResult(preview_closed = ShellPreviewClosed())
    }

    private suspend fun shown(next: Showing): Boolean {
        showing?.closed?.complete(false)
        showing = next
        return try {
            next.closed.await()
        } finally {
            if (showing === next) showing = null
        }
    }

    suspend fun show(file: ShellPreviewFile): ShellEffectResult {
        val request = ++generation
        val behind = background
        val view = withContext(Dispatchers.IO) { previewView(File(file.path), file.kind, file.media_type) }
            ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        if (view is PreviewView.Media && (behind || background || request != generation)) {
            return ShellEffectResult(done = ShellDone())
        }
        val details = shown(Showing(file, PreviewSource.OnDisk(File(file.path)), view, CompletableDeferred()))
        return if (file.play_on_open) {
            ShellEffectResult(preview_closed = ShellPreviewClosed(open_details = details))
        } else {
            ShellEffectResult(done = ShellDone())
        }
    }

    @Composable
    fun Host() {
        val current = showing ?: return
        val close = { current.closed.complete(false); Unit }
        Dialog(
            onDismissRequest = close,
            properties = DialogProperties(
                usePlatformDefaultWidth = false,
                decorFitsSystemWindows = false,
                securePolicy = sheetPolicy(current.sealed),
            ),
        ) {
            val view = LocalView.current
            val dark = centraidDark()
            SideEffect {
                (view.parent as? DialogWindowProvider)?.window?.let { window ->
                    WindowCompat.getInsetsController(window, view).apply {
                        isAppearanceLightStatusBars = !dark
                        isAppearanceLightNavigationBars = !dark
                    }
                }
            }
            Column(
                Modifier
                    .fillMaxSize()
                    .background(Surface.page)
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                    .semantics {
                        paneTitle = current.file.name
                        testTagsAsResourceId = true
                    }
                    .testTag("doc-preview"),
            ) {
                val listState = rememberLazyListState(initialFirstVisibleItemIndex = 0)
                val pages = (current.view as? PreviewView.Pages)?.count
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    BackKey(label = KitWords.BACK, testTag = "doc-preview-back", onPress = close)
                    Column(Modifier.weight(1f).semantics { heading() }, horizontalAlignment = Alignment.CenterHorizontally) {
                        KitText(current.file.name, KitType.Key, Surface.ink, maxLines = 1)
                        if (pages != null && pages > 1) {
                            KitText(
                                KitWords.pageOf((listState.firstVisibleItemIndex + 1).toString(), pages.toString()),
                                KitType.Meta,
                                Surface.meta,
                                Modifier.testTag("doc-preview-page"),
                            )
                        }
                    }
                    if (current.file.play_on_open) {
                        KitLink(
                            label = KitWords.DETAILS,
                            onClick = { current.closed.complete(true) },
                            modifier = Modifier.testTag("doc-preview-details"),
                            dense = true,
                        )
                    }
                    if (current.sealed) {
                        Spacer(Modifier.size(KitGeometry.ROW_MIN))
                    } else {
                        IconKey(
                            iconKey = "Share",
                            label = KitWords.SHARE,
                            testTag = "doc-preview-share",
                            onPress = { onShare(current.file) },
                        )
                    }
                }
                val file = File(current.file.path)
                val body = Modifier.weight(1f).fillMaxWidth()
                when (val view = current.view) {
                    is PreviewView.Media -> key(current) {
                        DocumentMedia(file, view.audioOnly, current.file.play_on_open, body.navigationBarsPadding())
                    }
                    is PreviewView.Office -> key(current) {
                        OfficePreview(view.preview, body.navigationBarsPadding()) { context ->
                            val request = generation
                            openOfficeCopy(context, current.file) {
                                showing === current && !background && generation == request
                            }
                        }
                    }
                    is PreviewView.Pages -> DocumentPages(current.source, view.count, listState, body)
                    is PreviewView.Picture -> DocumentPicture(current.source, view, body.navigationBarsPadding())
                    is PreviewView.Written -> DocumentWritten(view.text, view.cut, body)
                    is PreviewView.Message -> DocumentMessage(view.words, body.navigationBarsPadding())
                }
            }
        }
    }
}

@Composable
private fun DocumentMedia(file: File, audioOnly: Boolean, playOnOpen: Boolean, modifier: Modifier) {
    val media = rememberMediaPlayback(file.absolutePath, playOnOpen)
    if (media.failed) {
        DocumentMessage(KitWords.VIEWER_UNREADABLE, modifier)
        return
    }
    val video = media.hasVideo ?: !audioOnly
    Column(modifier, verticalArrangement = Arrangement.Center) {
        if (video) {
            Box(Modifier.weight(1f).fillMaxWidth().background(centraidColor("stage"))) {
                VideoStage(media)
            }
        }
        MediaTransport(media, "attachment-media", audioOnly = !video)
    }
}

@Composable
private fun DocumentPages(source: PreviewSource, count: Int, listState: LazyListState, modifier: Modifier) {
    BoxWithConstraints(modifier) {
        val gutter = KitGeometry.GUTTER
        val foot = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
        val width = with(LocalDensity.current) { (maxWidth - gutter * 2).roundToPx() }.coerceAtLeast(1)
        LazyColumn(
            Modifier.fillMaxSize(),
            state = listState,
            verticalArrangement = Arrangement.spacedBy(14.dp),
            contentPadding = PaddingValues(start = gutter, top = gutter, end = gutter, bottom = gutter + foot),
        ) {
            items(count, key = { it }) { index -> DocumentPage(source, index, width) }
        }
    }
}

@Composable
private fun DocumentPage(source: PreviewSource, index: Int, width: Int) {
    val page by produceState<ImageBitmap?>(initialValue = null, source, index, width) {
        value = withContext(Dispatchers.IO) {
            renderPdfPage(source, index) { pageWidth, pageHeight -> pdfPageScale(pageWidth, pageHeight, width) }?.asImageBitmap()
        }
    }
    val drawn = page
    if (drawn == null) {
        Box(Modifier.fillMaxWidth().aspectRatio(0.77f).background(Surface.card))
    } else {
        Image(
            bitmap = drawn,
            contentDescription = null, // decorative
            modifier = Modifier.fillMaxWidth().aspectRatio(drawn.width.toFloat() / drawn.height),
            contentScale = ContentScale.Fit,
        )
    }
}

@Composable
private fun DocumentPicture(source: PreviewSource, picture: PreviewView.Picture, modifier: Modifier) {
    BoxWithConstraints(modifier.padding(KitGeometry.GUTTER), contentAlignment = Alignment.Center) {
        val density = LocalDensity.current
        val boxWidth = with(density) { maxWidth.roundToPx() }
        val boxHeight = with(density) { maxHeight.roundToPx() }
        val image by produceState<ImageBitmap?>(initialValue = null, source, boxWidth, boxHeight) {
            value = withContext(Dispatchers.IO) {
                uprightPicture(source, fitSampleSize(picture.width, picture.height, boxWidth, boxHeight))?.asImageBitmap()
            }
        }
        var zoom by remember(source) { mutableFloatStateOf(1f) }
        var pan by remember(source) { mutableStateOf(Offset.Zero) }
        image?.let {
            Image(
                bitmap = it,
                contentDescription = null, // decorative
                modifier = Modifier
                    .fillMaxSize()
                    .pointerInput(source) {
                        detectTransformGestures { _, drag, change, _ ->
                            zoom = (zoom * change).coerceIn(1f, 6f)
                            pan = if (zoom == 1f) Offset.Zero else pan + drag
                        }
                    }
                    .graphicsLayer { scaleX = zoom; scaleY = zoom; translationX = pan.x; translationY = pan.y },
                contentScale = ContentScale.Fit,
            )
        }
    }
}

@Composable
internal fun DocumentWritten(text: String, cut: Boolean, modifier: Modifier) {
    Column(
        modifier
            .verticalScroll(rememberScrollState())
            .navigationBarsPadding()
            .padding(KitGeometry.GUTTER)
            .kitCard()
            .padding(KitGeometry.CARD_INSET)
            .testTag("doc-preview-text"),
    ) {
        KitText(text, KitType.Row, Surface.ink)
        if (cut) KitText(KitWords.VIEWER_CUT, KitType.Meta, Surface.meta, Modifier.padding(top = 12.dp).testTag("doc-preview-cut"))
    }
}

@Composable
private fun DocumentMessage(words: String, modifier: Modifier) {
    Column(
        modifier.padding(32.dp).testTag("doc-preview-message"),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        CentraidIcon(iconKey = "FileText", tint = Surface.meta, size = 48.dp)
        androidx.compose.material3.Text(words, style = kitTextStyle(KitType.Row), color = Surface.body, textAlign = TextAlign.Center)
    }
}
