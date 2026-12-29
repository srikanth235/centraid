package org.centraid.android.kit

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.webkit.MimeTypeMap
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import centraid.core.v1.ShellPreviewFile
import centraid.core.v1.ShellShareItem
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.centraid.android.screens.shareCopy
import org.centraid.android.session.ShareCopyCache

@Composable
internal fun OfficePreview(preview: OfficeText?, modifier: Modifier, openCopy: suspend (Context) -> String?) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var message by remember { mutableStateOf<String?>(null) }
    var opening by remember { mutableStateOf(false) }
    Column(
        modifier.padding(vertical = KitGeometry.GUTTER).testTag("office-preview"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
    ) {
        if (preview != null) {
            KitText(KitWords.OFFICE_TEXT, KitType.Meta, Surface.meta)
            DocumentWritten(preview.text, preview.cut, Modifier.weight(1f).fillMaxWidth())
        } else {
            CentraidIcon(iconKey = "FileText", tint = Surface.meta, size = 48.dp)
        }
        val info = if (preview == null) KitWords.OFFICE_EXTERNAL else KitWords.OFFICE_LAYOUT
        val inset = Modifier.padding(horizontal = KitGeometry.GUTTER)
        KitText(message ?: info, KitType.Meta, Surface.meta, inset, textAlign = TextAlign.Center)
        ChoiceStack(inset) {
            OutlineButton(KitWords.OFFICE_OPEN, testTag = "office-open", enabled = !opening) {
                if (!opening) {
                    opening = true
                    scope.launch {
                        try {
                            message = openCopy(context)
                        } finally {
                            opening = false
                        }
                    }
                }
            }
        }
    }
}

internal suspend fun openOfficeCopy(
    context: Context,
    file: ShellPreviewFile,
    mayOpen: () -> Boolean = { true },
): String? {
    var folder: File? = null
    var launched = false
    return try {
        val copy = withContext(Dispatchers.IO) {
            val lease = ShareCopyCache.create(context, retainUntilReturn = true)
            folder = lease
            val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(file.media_type)
            val name = if (!extension.isNullOrEmpty() && !file.name.endsWith(".$extension", ignoreCase = true)) {
                "${file.name}.$extension"
            } else file.name
            val item = ShellShareItem(name = name, media_type = file.media_type, path = file.path)
            shareCopy(context, item, lease)
        }
        if (!mayOpen() || !copy.isFile) return KitWords.OFFICE_FAILED
        val uri = FileProvider.getUriForFile(context, context.packageName + ".photocopies", copy)
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, file.media_type)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        context.startActivity(intent)
        launched = true
        null
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: ActivityNotFoundException) {
        KitWords.OFFICE_MISSING
    } catch (_: Exception) {
        KitWords.OFFICE_FAILED
    } finally {
        if (!launched) folder?.let { lease ->
            withContext(NonCancellable + Dispatchers.IO) { ShareCopyCache.discard(lease) }
        }
    }
}
