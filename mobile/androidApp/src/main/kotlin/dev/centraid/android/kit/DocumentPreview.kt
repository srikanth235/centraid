package dev.centraid.android.kit

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import centraid.core.v1.ShellPreviewFile
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * THE DOCUMENT ITSELF, FULL SCREEN, inside Centraid: a PDF's pages or an image, drawn from the
 * file the vault keeps. No other app is handed the original (the rule `shared_copies.xml` states),
 * so there is no platform viewer here. Done closes it, back on the document's page.
 */
internal class DocumentPreviewDoor {
    private class Showing(val file: ShellPreviewFile, val closed: CompletableDeferred<Unit>)

    private var showing by mutableStateOf<Showing?>(null)

    suspend fun show(file: ShellPreviewFile) {
        val next = Showing(file, CompletableDeferred())
        showing?.closed?.complete(Unit)
        showing = next
        try {
            next.closed.await()
        } finally {
            if (showing === next) showing = null
        }
    }

    @Composable
    fun Host() {
        val current = showing ?: return
        val close = { current.closed.complete(Unit); Unit }
        Dialog(
            onDismissRequest = close,
            properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
        ) {
            Column(Modifier.fillMaxSize().background(Surface.page).safeDrawingPadding().testTag("doc-preview")) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    OutlineButton(label = KitWords.DONE, testTag = "doc-preview-done", onPress = close)
                    KitText(
                        current.file.name,
                        KitType.Row,
                        Surface.ink,
                        modifier = Modifier.weight(1f),
                        maxLines = 1,
                    )
                }
                DocumentPages(File(current.file.path), current.file.media_type)
            }
        }
    }
}

@Composable
private fun DocumentPages(file: File, mediaType: String) {
    val pages by produceState(initialValue = 0, file) {
        value = if (mediaType.startsWith("application/pdf")) withContext(Dispatchers.IO) { pdfPageCount(file) } else 0
    }
    if (pages == 0) {
        Box(Modifier.fillMaxSize().padding(16.dp), contentAlignment = Alignment.Center) {
            ContentImage(path = file.absolutePath, fit = true)
        }
        return
    }
    LazyColumn(
        Modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(14.dp),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp),
    ) {
        items(pages) { index -> DocumentPage(file, index) }
    }
}

@Composable
private fun DocumentPage(file: File, index: Int) {
    val page by produceState<ImageBitmap?>(initialValue = null, file, index) {
        value = withContext(Dispatchers.IO) { pdfPage(file, index)?.asImageBitmap() }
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
