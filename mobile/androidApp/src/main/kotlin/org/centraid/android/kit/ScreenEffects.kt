package org.centraid.android.kit

import androidx.core.content.ContextCompat
import android.content.pm.PackageManager
import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.view.HapticFeedbackConstants
import android.view.Window
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.ActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContract
import androidx.activity.result.contract.ActivityResultContracts
import androidx.health.connect.client.PermissionController
import androidx.activity.result.IntentSenderRequest
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import centraid.core.v1.CodeScanned
import centraid.core.v1.EffectDone
import centraid.core.v1.EffectFailed
import centraid.core.v1.EffectRequest
import centraid.core.v1.EffectResult
import centraid.core.v1.HapticKind
import centraid.core.v1.Route
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellPicked
import centraid.core.v1.ShellPickedItem
import centraid.core.v1.ShellPhotoDelete
import centraid.core.v1.ShellPhotoDeleted
import centraid.core.v1.ShellOpenScreen
import centraid.core.v1.ShellScanned
import org.centraid.android.screens.words.CodeScan
import android.provider.MediaStore
import org.centraid.android.session.existingStoreGrant
import org.centraid.android.session.has
import org.centraid.android.backup.LibraryDeletion
import centraid.core.v1.OwnerCheck
import centraid.core.v1.OwnerChecked
import org.centraid.android.screens.mediaPermissions
import org.centraid.android.screens.performExportOriginals
import org.centraid.android.session.AppSession
import org.centraid.android.session.Stage
import org.centraid.android.session.LibraryRoll
import org.centraid.core.CentraidCore
import org.centraid.android.session.PendingUiAsk
import org.centraid.android.session.UiHost
import java.io.File
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal fun performOpenScreenEffect(
    requested: ShellOpenScreen,
    openRoute: (Route) -> Unit,
): EffectResult {
    val route = requested.route
        ?: return EffectResult(failed = EffectFailed(reason = EffectReason.UNAVAILABLE))
    openRoute(route)
    return EffectResult(done = EffectDone())
}

@Composable
internal fun <I, O> PendingUiAsk<I, O>.Host(contract: ActivityResultContract<I, O>) {
    val pending by current.collectAsStateWithLifecycle()
    val request = pending ?: return
    key(request) {
        val launcher = rememberLauncherForActivityResult(contract, request::answer)
        LaunchedEffect(request) { request.launch { launcher.launch(it) } }
    }
}

/**
 * THE ACTIVITY'S HALF OF THE PLATFORM WORK (#1135). The session performs every effect that needs
 * only a context (`session/ShellEffects.kt`); this composition hands it the ones that need the
 * activity — a haptic, a system prompt, a picker, the owner's check, a scan, a sheet, a page pushed —
 * for as long as it is composed, and nothing else. Nothing here names a screen or decides anything.
 *
 * The active room supplies the effect selectors and payloads. This layer only runs Android-owned
 * prompts, pickers, scans, owner checks, and system confirmations, then returns their typed result.
 */
@Composable
internal fun HostScreenEffects(
    session: AppSession.Open,
    openRoute: (Route) -> Unit,
) {
    val context = LocalContext.current
    val view = LocalView.current
    val asks = session.uiAsks
    asks.permission.Host(ActivityResultContracts.RequestPermission())
    asks.permissions.Host(ActivityResultContracts.RequestMultiplePermissions())
    asks.file.Host(ActivityResultContracts.OpenDocument())
    asks.files.Host(ActivityResultContracts.OpenMultipleDocuments())
    asks.photos.Host(ActivityResultContracts.PickMultipleVisualMedia(20))
    asks.photo.Host(ActivityResultContracts.PickVisualMedia())
    asks.delete.Host(ActivityResultContracts.StartIntentSenderForResult())
    asks.folder.Host(ActivityResultContracts.OpenDocumentTree())
    asks.scan.Host(TakeScanPage())
    asks.health.Host(PermissionController.createRequestPermissionResultContract())
    asks.save.Host(ActivityResultContracts.CreateDocument("*/*"))
    val scanDoor = asks.codeScan
    scanDoor.Host()
    val previewDoor = asks.preview
    val shareScope = rememberCoroutineScope()
    previewDoor.onShare = { file ->
        shareScope.launch {
            val item = centraid.core.v1.ShellShareItem(
                name = file.name,
                media_type = file.media_type,
                path = file.original_path.ifEmpty { file.path },
            )
            session.effects.performShell(ShellEffect(share = centraid.core.v1.ShellShare(items = listOf(item))))
        }
    }
    previewDoor.Host()
    LaunchedEffect(session) {
        session.rooms.tabs.collect { if (session.rooms.showsWall()) previewDoor.lock() }
    }
    val scanNextPageDoor = asks.scanNextPage
    scanNextPageDoor.Host()

    val host = remember(session) {
        object : UiHost {
            val screenshotShield = ScreenshotShieldLease()

        private suspend fun mayUseCamera(): Boolean =
            context.has(Manifest.permission.CAMERA) || asks.permission.ask(Manifest.permission.CAMERA)

        override suspend fun askMedia() {
            withContext(Dispatchers.Main) { asks.permissions.ask(mediaPermissions()) }
        }

        override suspend fun followCameraRoll(askPermission: Boolean): centraid.core.v1.FollowGrant {
            if (askPermission) askMedia()
            return existingStoreGrant(context, "camera_roll")
        }

        override suspend fun pickFollowFolder(): org.centraid.android.session.FollowFolderPick {
            val documents = DocumentsContract.buildDocumentUri(
                "com.android.externalstorage.documents",
                "primary:${Environment.DIRECTORY_DOCUMENTS}",
            )
            val tree = withContext(Dispatchers.Main) { asks.folder.ask(documents) }
                ?: return org.centraid.android.session.FollowFolderPick(centraid.core.v1.FollowGrant.FOLLOW_GRANT_CANCELLED)
            return org.centraid.android.session.FollowFolderPick(centraid.core.v1.FollowGrant.FOLLOW_GRANT_GRANTED, tree.toString())
        }

        override suspend fun askHealthPermissions(permissions: Set<String>): Set<String> = withContext(Dispatchers.Main) {
            asks.health.ask(permissions)
        }

        override suspend fun askStorePermission(system: String, askPermission: Boolean): Boolean {
            val permission = when (system) {
                "contacts" -> Manifest.permission.READ_CONTACTS
                "calendar" -> Manifest.permission.READ_CALENDAR
                else -> return false
            }
            if (context.has(permission)) return true
            return askPermission && ask(permission)
        }

        override suspend fun ask(permission: String): Boolean =
            withContext(Dispatchers.Main) { asks.permission.ask(permission) }

        override suspend fun askAny(permissions: List<String>): Boolean =
            withContext(Dispatchers.Main) { asks.permissions.ask(permissions.toTypedArray()) }.containsValue(true)

        override suspend fun performShell(effect: ShellEffect): ShellEffectResult = withContext(Dispatchers.Main) {
            when {
                effect.owner_check != null -> checkOwner(context, effect.owner_check!!)
                effect.preview_file != null -> previewDoor.show(effect.preview_file!!)
                effect.show_sealed_file != null -> previewDoor.show(context, effect.show_sealed_file!!)
                effect.save_file != null -> saveRoomFile(context, effect.save_file!!, asks.save.ask(effect.save_file!!.name))
                effect.pick_file != null -> {
                    val pick = effect.pick_file!!
                    val result = if (pick.multiple) {
                        asks.files.ask(pickerTypes(pick.types))
                    } else {
                        listOfNotNull(asks.file.ask(pickerTypes(pick.types)))
                    }
                    if (pick.temporary) copiesToRead(context, result) else pickedItems(context, session.core, result)
                }
                effect.pick_photo?.camera == true -> if (mayUseCamera()) {
                    capturePhoto(context, session.core, effect.pick_photo!!.temporary, asks.scan::ask)
                } else {
                    ShellEffectResult(failed = ShellFailed(reason = EffectReason.DENIED))
                }
                effect.pick_photo != null -> {
                    val pick = effect.pick_photo!!
                    val media = when {
                        pick.video -> PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.VideoOnly)
                        else -> PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)
                    }
                    val result = if (pick.multiple) {
                        asks.photos.ask(media)
                    } else {
                        listOfNotNull(asks.photo.ask(media))
                    }
                    if (pick.temporary) copiesToRead(context, result)
                    else pickedItems(context, session.core, result, forChat = pick.for_chat)
                }
                effect.scan_document != null -> if (mayUseCamera()) {
                    captureDocument(
                        context,
                        session.core,
                        asks.scan::ask,
                        effect.scan_document!!.temporary,
                        scanNextPageDoor::ask,
                    )
                } else {
                    ShellEffectResult(failed = ShellFailed(reason = EffectReason.DENIED))
                }
                effect.scan_code != null -> when (val scan = scanDoor.scanSetupCode(effect.scan_code!!)) {
                    is CodeScan.Read -> ShellEffectResult(scanned = ShellScanned(text = scan.text))
                    CodeScan.TypeInstead -> ShellEffectResult(scanned = ShellScanned(type_instead = true))
                    CodeScan.Refused -> ShellEffectResult(failed = ShellFailed(reason = EffectReason.DENIED))
                    CodeScan.Closed ->
                        ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
                }
                effect.render_edit != null -> renderPhotoEdit(context, session.core, effect.render_edit!!)
                effect.photo_delete != null -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    deletePhotos(context, session.core, effect.photo_delete!!, asks.delete::ask)
                } else {
                    ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
                }
                effect.open_screen != null -> {
                    val opened = performOpenScreenEffect(effect.open_screen!!, openRoute)
                    if (opened.done != null) {
                        ShellEffectResult(done = ShellDone())
                    } else {
                        ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
                    }
                }
                else -> ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
            }
        }

        override suspend fun perform(request: EffectRequest, answer: (EffectResult) -> Unit): EffectResult? =
            withContext(Dispatchers.Main) {
                val effect = request.effect ?: return@withContext failed(EffectReason.UNSUPPORTED)
                when {
                    effect.haptic != null -> {
                        view.performHapticFeedback(hapticOf(effect.haptic!!.kind))
                        EffectResult(done = EffectDone())
                    }
                    effect.screenshot_shield != null -> {
                        // COUNTED with the secure views' holds (`SecureHolds`): one shield is one hold.
                        screenshotShield.set(effect.screenshot_shield!!.on, context.activity()?.window)
                        EffectResult(done = EffectDone())
                    }
                    effect.owner_check != null -> OwnerPrompt.check(context, effect.owner_check!!, request.effect_id)
                    effect.scan_code != null ->
                        scanDoor.scan(effect.scan_code!!.photo_label)?.let { EffectResult(code_scanned = CodeScanned(text = it)) }
                            ?: EffectResult(failed = EffectFailed(reason = EffectReason.CANCELLED, cancelled = true))
                    effect.model_download != null -> if (ModelFileTransfer.download(context, effect.model_download!!)) {
                        EffectResult(done = EffectDone())
                    } else {
                        failed(EffectReason.FAILED)
                    }
                    effect.delete_model_file != null -> ChatEffects.deleteModelFile(context, effect.delete_model_file!!)
                    effect.export_originals != null ->
                        effectAttempt { performExportOriginals(context, session.core, effect.export_originals!!) }
                            .getOrElse { failed(EffectReason.FAILED) }
                    effect.save_file != null -> {
                        val file = effect.save_file!!
                        saveFile(context, file, asks.save.ask(file.name))
                    }
                    effect.save_file_path != null -> {
                        val file = effect.save_file_path!!
                        try {
                            saveFilePath(file, asks.save.ask(file.name), context)
                        } finally {
                            withContext(NonCancellable + Dispatchers.IO) { File(file.path).delete() }
                        }
                    }
                    effect.open_route != null -> {
                        effect.open_route!!.route?.let(openRoute)
                        EffectResult(done = EffectDone())
                    }
                    effect.pick_file != null -> failed(EffectReason.UNSUPPORTED)
                    else -> failed(EffectReason.UNSUPPORTED)
                }
            }
        }
    }
    DisposableEffect(session, host) {
        session.effects.ui = host
        onDispose {
            host.screenshotShield.release()
            if (session.effects.ui === host) {
                session.effects.ui = null
            }
        }
    }
}

/** One UI host's counted FLAG_SECURE lease; survives Activity disposal only until that host leaves. */
internal class ScreenshotShieldLease {
    private var heldWindow: Window? = null

    fun set(on: Boolean, window: Window?) {
        if (on) {
            if (heldWindow == null && window != null) {
                SecureHolds.take(window)
                heldWindow = window
            }
        } else {
            release()
        }
    }

    fun release() {
        heldWindow?.let(SecureHolds::release)
        heldWindow = null
    }
}

internal suspend fun checkOwner(context: Context, asked: centraid.core.v1.ShellOwnerCheck): ShellEffectResult =
    shellOwnerAnswer(
        asked.cancel,
        OwnerPrompt.check(context, ownerCheckRequest(asked)),
        noPasscode = OwnerPrompt.noScreenLock(context),
    )

internal fun ownerCheckRequest(effect: centraid.core.v1.ShellOwnerCheck): OwnerCheck = OwnerCheck(
    ask = !effect.cancel,
    cancel = effect.cancel,
    reason = effect.reason,
    title = effect.reason,
)

internal fun shellOwnerAnswer(
    cancelRequested: Boolean,
    checked: EffectResult,
    noPasscode: Boolean = false,
): ShellEffectResult {
    if (cancelRequested) return ShellEffectResult(done = ShellDone())
    if (noPasscode) return ShellEffectResult(owner = centraid.core.v1.ShellOwner(no_passcode = true))
    val answer = checked.owner_checked ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.FAILED))
    if (!answer.available || answer.outcome == OwnerChecked.Outcome.OUTCOME_UNAVAILABLE) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    }
    if (answer.outcome == OwnerChecked.Outcome.OUTCOME_FAILED || answer.outcome == OwnerChecked.Outcome.OUTCOME_LOCKED_OUT) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.FAILED))
    }
    return ShellEffectResult(
        owner = centraid.core.v1.ShellOwner(
            passed = answer.outcome == OwnerChecked.Outcome.OUTCOME_SUCCEEDED,
            cancelled = answer.outcome == OwnerChecked.Outcome.OUTCOME_CANCELLED,
        ),
    )
}

private suspend fun saveRoomFile(context: Context, file: centraid.core.v1.ShellSaveFile, uri: android.net.Uri?): ShellEffectResult {
    uri ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
    return withContext(Dispatchers.IO) {
        try {
            File(file.path).inputStream().use { input ->
                context.contentResolver.openOutputStream(uri)?.use { output -> input.copyTo(output) } ?: error("unwritable")
            }
            ShellEffectResult(done = ShellDone())
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
        }
    }
}

/** For `ShellPickFile.temporary`: the core deletes each copy as soon as it has read it. */
internal suspend fun copiesToRead(context: Context, uris: List<android.net.Uri>): ShellEffectResult {
    if (uris.isEmpty()) return ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
    return withContext(Dispatchers.IO) {
        val copies = mutableListOf<File>()
        try {
            val items = uris.map { uri ->
                val copy = FilesToRead.create(context).also(copies::add)
                val input = context.contentResolver.openInputStream(uri) ?: error("unreadable")
                input.use { source -> copy.outputStream().use { source.copyTo(it) } }
                ShellPickedItem(
                    path = copy.path,
                    name = displayName(context, uri),
                    media_type = context.contentResolver.getType(uri).orEmpty().ifBlank { "application/octet-stream" },
                    size = copy.length(),
                )
            }
            ShellEffectResult(picked = ShellPicked(items = items))
        } catch (cancelled: CancellationException) {
            copies.forEach(File::delete)
            throw cancelled
        } catch (_: Exception) {
            copies.forEach(File::delete)
            ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        }
    }
}

private fun displayName(context: Context, uri: android.net.Uri): String =
    context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) cursor.getString(0) else null
    }.orEmpty()

private suspend fun pickedItems(
    context: Context,
    core: org.centraid.core.CentraidCore,
    uris: List<android.net.Uri>,
    forChat: Boolean = false,
): ShellEffectResult {
    if (uris.isEmpty()) return ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
    return withContext(Dispatchers.IO) {
        try {
            val items = uris.map { uri ->
                val resolver = context.contentResolver
                val displayName = displayName(context, uri)
                val mediaType = resolver.getType(uri).orEmpty().ifBlank { "application/octet-stream" }
                if (forChat) {
                    return@map AndroidOcrExtractor.prepare(context, uri, displayName) ?: error("unreadable image")
                }
                val handle = resolver.openInputStream(uri)?.use { input ->
                    when (val result = Stage.stage(core, mediaType, 0L, read = Stage.slices(input))) {
                        is Stage.Outcome.Staged -> result.handle
                        is Stage.Outcome.Refused -> error("staging the selected bytes failed")
                    }
                } ?: error("unreadable")
                ShellPickedItem(
                    stage_handle = handle,
                    name = displayName,
                    media_type = mediaType,
                    size = handle.byte_size,
                )
            }
            ShellEffectResult(picked = ShellPicked(items = items))
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        }
    }
}

@androidx.annotation.RequiresApi(android.os.Build.VERSION_CODES.R)
private suspend fun deletePhotos(
    context: Context,
    core: CentraidCore,
    request: ShellPhotoDelete,
    confirmDelete: suspend (IntentSenderRequest) -> ActivityResult,
): ShellEffectResult {
    if (request.items.isEmpty()) return ShellEffectResult(done = ShellDone())
    val entries = request.items.map { item ->
        if (item.os_ref.isBlank() || item.byte_size <= 0L) {
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        }
        val target = LibraryDeletion.target("image/*", item.os_ref)
            ?: LibraryDeletion.target("video/*", item.os_ref)
            ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        val collection = if (target.video) MediaStore.Video.Media.getContentUri(target.volume) else MediaStore.Images.Media.getContentUri(target.volume)
        item to android.content.ContentUris.withAppendedId(collection, target.id)
    }
    val result = try {
        LibraryDeletion.deleteVerified(
            items = entries,
            expected = { (item, _) -> LibraryDeletion.Observation(Stage.hex(item.content_hash), item.byte_size) },
            observe = { (item, _) ->
                withContext(Dispatchers.IO) {
                    val hashed = LibraryRoll.hashOnly(
                        context,
                        core,
                        ref = item.os_ref,
                        expectedSize = item.byte_size,
                    )
                    if (hashed.ready) LibraryDeletion.Observation(hashed.contentHash, hashed.byteSize) else null
                }
            },
            confirm = {
                val pending = MediaStore.createDeleteRequest(context.contentResolver, entries.map { it.second })
                confirmDelete(IntentSenderRequest.Builder(pending.intentSender).build()).resultCode == Activity.RESULT_OK
            },
            stillThere = { (_, uri) ->
                withContext(Dispatchers.IO) {
                    runCatching {
                        val cursor = context.contentResolver.query(uri, arrayOf(MediaStore.MediaColumns._ID), null, null, null)
                            ?: return@runCatching null
                        cursor.use { it.moveToFirst() }
                    }.getOrNull()
                }
            },
        )
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
    }
    return when (result) {
        is LibraryDeletion.VerifiedDelete.Deleted<*> ->
            ShellEffectResult(
                photo_deleted = ShellPhotoDeleted(
                    os_refs = result.items.mapNotNull {
                        (it as? Pair<*, *>)?.first as? centraid.core.v1.ShellPhotoDeleteItem
                    }.map { it.os_ref },
                ),
            )
        LibraryDeletion.VerifiedDelete.Changed -> ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
        LibraryDeletion.VerifiedDelete.Cancelled -> ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
        LibraryDeletion.VerifiedDelete.Failed -> ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
    }
}

/** `SaveFile`: Rust's bytes to the document the member named and nowhere else; a dismissal is a cancel. */
private suspend fun saveFile(context: Context, file: centraid.core.v1.SaveFile, uri: android.net.Uri?): EffectResult {
    uri ?: return EffectResult(failed = EffectFailed(reason = EffectReason.CANCELLED, cancelled = true))
    return withContext(Dispatchers.IO) {
        try {
            context.contentResolver.openOutputStream(uri)?.use { it.write(file.content.toByteArray()) } ?: error("unwritable")
            EffectResult(done = EffectDone())
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.w("Centraid", "the saved file was not written: $error")
            failed(error.writeFailureReason(EffectReason.UNWRITABLE))
        }
    }
}

/**
 * `SaveFilePath`: the staged file (a streamed export, too large to hold in memory) copied to the
 * document the member named, in 64 KiB pieces from an input stream to the resolver's output
 * stream; a dismissal is a cancel. The caller deletes the staged file.
 */
private suspend fun saveFilePath(file: centraid.core.v1.SaveFilePath, uri: android.net.Uri?, context: Context): EffectResult {
    uri ?: return EffectResult(failed = EffectFailed(reason = EffectReason.CANCELLED, cancelled = true))
    return withContext(Dispatchers.IO) {
        try {
            File(file.path).inputStream().use { input ->
                context.contentResolver.openOutputStream(uri)?.use { output -> input.copyTo(output, 64 * 1024) } ?: error("unwritable")
            }
            EffectResult(done = EffectDone())
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            // LOGGED, NOT SWALLOWED: a save that leaves 0 bytes must say why.
            Log.w("Centraid", "the export was not written: $error")
            failed(error.writeFailureReason(EffectReason.UNWRITABLE))
        }
    }
}

private fun failed(reason: String) = EffectResult(failed = EffectFailed(reason = reason))

private tailrec fun Context.activity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.activity()
    else -> null
}

internal fun hapticOf(kind: HapticKind): Int = when (kind) {
    HapticKind.HAPTIC_KIND_SELECTION -> HapticFeedbackConstants.CLOCK_TICK
    HapticKind.HAPTIC_KIND_SUCCESS ->
        if (android.os.Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.LONG_PRESS
    HapticKind.HAPTIC_KIND_ERROR ->
        if (android.os.Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS
    else -> HapticFeedbackConstants.LONG_PRESS
}

/** The system camera writes the page into our provider, so the intent carries the write grant. */
private class TakeScanPage : ActivityResultContracts.TakePicture() {
    override fun createIntent(context: android.content.Context, input: android.net.Uri) =
        super.createIntent(context, input).apply {
            clipData = android.content.ClipData.newRawUri("", input)
            addFlags(android.content.Intent.FLAG_GRANT_WRITE_URI_PERMISSION or android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
}
