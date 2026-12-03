package dev.centraid.android.kit

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.graphics.BitmapFactory
import android.net.Uri
import android.provider.OpenableColumns
import android.view.HapticFeedbackConstants
import android.view.Window
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.health.connect.client.PermissionController
import androidx.core.content.FileProvider
import androidx.activity.result.IntentSenderRequest
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import centraid.core.v1.BytesPicked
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
import centraid.core.v1.ShellPhotoDeleteItem
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import dev.centraid.core.CoreOutcome
import centraid.core.v1.ShellPhotoDeleted
import centraid.core.v1.ShellOpenScreen
import android.provider.MediaStore
import dev.centraid.android.backup.LibraryRefs
import dev.centraid.android.backup.LibraryDeletion
import centraid.core.v1.OwnerCheck
import centraid.core.v1.OwnerChecked
import dev.centraid.android.screens.mediaPermissions
import dev.centraid.android.screens.performExportOriginals
import dev.centraid.android.screens.words.CodeScanDoor
import dev.centraid.android.session.AppSession
import dev.centraid.android.session.Stage
import dev.centraid.android.session.LibraryRoll
import dev.centraid.core.CentraidCore
import dev.centraid.android.session.PendingUiAsk
import dev.centraid.android.session.UiHost
import java.io.File
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import okio.ByteString.Companion.toByteString

internal fun performOpenScreenEffect(
    requested: ShellOpenScreen,
    openRoute: (Route) -> Unit,
): EffectResult {
    val route = requested.route
        ?: return EffectResult(failed = EffectFailed(reason = EffectReason.UNAVAILABLE))
    openRoute(route)
    return EffectResult(done = EffectDone())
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
    val asking = session.uiAsks.permission
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { asking.answer(it) }
    val mediaAsk = session.uiAsks.media
    val mediaLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { mediaAsk.answer(Unit) }
    val picking = session.uiAsks.file
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { picking.answer(it) }
    val pickingMany = session.uiAsks.files
    val manyPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { pickingMany.answer(it) }
    val photoPicking = session.uiAsks.photos
    val photoPicker = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(20)) { photoPicking.answer(it) }
    val photoPickingSingle = session.uiAsks.photo
    val photoPickerSingle = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { photoPickingSingle.answer(it) }
    val deleting = session.uiAsks.delete
    val deleteLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartIntentSenderForResult()) { deleting.answer(it.resultCode) }
    val pickingFolder = session.uiAsks.folder
    val folderPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { pickingFolder.answer(it) }
    val takingScan = session.uiAsks.scan
    val scanCamera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { takingScan.answer(it) }
    val askingHealth = session.uiAsks.health
    val healthPermissionLauncher = rememberLauncherForActivityResult(PermissionController.createRequestPermissionResultContract()) {
        askingHealth.answer(it)
    }
    val saving = SaveSheet.ask
    val saver = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("*/*")) { saving.answer(it) }
    val scanDoor = remember { CodeScanDoor() }
    scanDoor.Host()

    val host = remember(session) {
        object : UiHost {
            val screenshotShield = ScreenshotShieldLease()

        override suspend fun askMedia() {
            withContext(Dispatchers.Main) { mediaAsk.ask { mediaLauncher.launch(mediaPermissions()) } }
        }

        override suspend fun followCameraRoll(askPermission: Boolean): centraid.core.v1.FollowGrant {
            if (askPermission) askMedia()
            val imagePermission = if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_IMAGES else Manifest.permission.READ_EXTERNAL_STORAGE
            val granted = context.checkSelfPermission(imagePermission) == android.content.pm.PackageManager.PERMISSION_GRANTED
            if (granted) return centraid.core.v1.FollowGrant.FOLLOW_GRANT_GRANTED
            val selectedOnly = Build.VERSION.SDK_INT >= 34 &&
                context.checkSelfPermission(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) == android.content.pm.PackageManager.PERMISSION_GRANTED
            return if (selectedOnly) centraid.core.v1.FollowGrant.FOLLOW_GRANT_LIMITED else centraid.core.v1.FollowGrant.FOLLOW_GRANT_REFUSED
        }

        override suspend fun pickFollowFolder(): dev.centraid.android.session.FollowFolderPick {
            val tree = withContext(Dispatchers.Main) { pickingFolder.ask { folderPicker.launch(null) } }
                ?: return dev.centraid.android.session.FollowFolderPick(centraid.core.v1.FollowGrant.FOLLOW_GRANT_CANCELLED)
            return try {
                context.contentResolver.takePersistableUriPermission(
                    tree,
                    android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION,
                )
                dev.centraid.android.session.FollowFolderPick(centraid.core.v1.FollowGrant.FOLLOW_GRANT_GRANTED, tree.toString())
            } catch (_: SecurityException) {
                dev.centraid.android.session.FollowFolderPick(centraid.core.v1.FollowGrant.FOLLOW_GRANT_UNAVAILABLE)
            }
        }

        override suspend fun askHealthPermissions(permissions: Set<String>): Set<String> = withContext(Dispatchers.Main) {
            askingHealth.ask { healthPermissionLauncher.launch(permissions) }
        }

        override suspend fun askStorePermission(system: String, askPermission: Boolean): Boolean {
            val permission = when (system) {
                "contacts" -> Manifest.permission.READ_CONTACTS
                "calendar" -> Manifest.permission.READ_CALENDAR
                else -> return false
            }
            if (context.checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED) return true
            return askPermission && ask(permission)
        }

        override suspend fun ask(permission: String): Boolean =
            withContext(Dispatchers.Main) { asking.ask { launcher.launch(permission) } }

        override suspend fun performShell(effect: ShellEffect): ShellEffectResult = withContext(Dispatchers.Main) {
            when {
                effect.owner_check != null -> {
                    val requested = effect.owner_check!!
                    val check = ownerCheckRequest(requested)
                    val checked = OwnerPrompt.check(context, check)
                    shellOwnerAnswer(requested.cancel, checked)
                }
                effect.save_file != null -> saveRoomFile(context, effect.save_file!!, saving.ask { saver.launch(effect.save_file!!.name) })
                effect.pick_file != null -> {
                    val pick = effect.pick_file!!
                    val result = if (pick.multiple) {
                        pickingMany.ask { manyPicker.launch(pickerTypes(pick.types)) }
                    } else {
                        listOfNotNull(picking.ask { picker.launch(pickerTypes(pick.types)) })
                    }
                    pickedItems(context, session.core, result)
                }
                effect.pick_photo != null -> {
                    val pick = effect.pick_photo!!
                    val media = when {
                        pick.video -> PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.VideoOnly)
                        else -> PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)
                    }
                    val result = if (pick.multiple) {
                        photoPicking.ask { photoPicker.launch(media) }
                    } else {
                        listOfNotNull(photoPickingSingle.ask { photoPickerSingle.launch(media) })
                    }
                    pickedItems(context, session.core, result, forChat = pick.for_chat)
                }
                effect.scan_document != null -> captureDocument(
                    context,
                    session.core,
                    { launch -> takingScan.ask(launch) },
                    scanCamera::launch,
                )
                effect.release_photos != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> {
                    val batch = effect.release_photos!!
                    val result = session.core.call(Envelope(request = Request(releasable = batch)))
                    val checked = (result as? CoreOutcome.Answered)?.value?.response?.releasable
                    if (batch.verify.isEmpty() || checked?.verified != true || checked.items != batch.verify) {
                        ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
                    } else {
                        val items = checked.items.map {
                            ShellPhotoDeleteItem(os_ref = it.os_ref, content_hash = it.content_hash, byte_size = it.size)
                        }
                        deletePhotos(context, session.core, ShellPhotoDelete(items = items), deleting, deleteLauncher::launch)
                    }
                }
                effect.photo_delete != null -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    deletePhotos(context, session.core, effect.photo_delete!!, deleting, deleteLauncher::launch)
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
                    effect.owner_check != null -> OwnerPrompt.check(context, effect.owner_check!!)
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
                    effect.pick_bytes != null && effect.pick_bytes!!.folder ->
                        pickFolder(context, pickingFolder.ask { folderPicker.launch(null) }, effect.pick_bytes!!.accept, limitsOf(effect.pick_bytes!!))
                    effect.pick_bytes != null && effect.pick_bytes!!.multiple ->
                        pickMany(context, pickingMany.ask { manyPicker.launch(pickerTypes(effect.pick_bytes!!.accept)) }, limitsOf(effect.pick_bytes!!))
                    effect.pick_bytes != null ->
                        pickBytes(context, picking.ask { picker.launch(pickerTypes(effect.pick_bytes!!.accept)) }, limitsOf(effect.pick_bytes!!))
                    effect.save_file != null -> {
                        val file = effect.save_file!!
                        saveFile(context, file, saving.ask { saver.launch(file.name) })
                    }
                    effect.save_file_path != null -> {
                        val file = effect.save_file_path!!
                        try {
                            saveFilePath(file, saving.ask { saver.launch(file.name) }, context)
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
            if (session.effects.ui === host) session.effects.ui = null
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

internal fun ownerCheckRequest(effect: centraid.core.v1.ShellOwnerCheck): OwnerCheck = OwnerCheck(
    ask = !effect.cancel,
    cancel = effect.cancel,
    reason = effect.reason,
    title = effect.reason,
)

internal fun shellOwnerAnswer(cancelRequested: Boolean, checked: EffectResult): ShellEffectResult {
    if (cancelRequested) return ShellEffectResult(done = ShellDone())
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

/** The save sheet's answer, held for the life of the process (see [HostScreenEffects]). */
private object SaveSheet {
    val ask = PendingUiAsk<android.net.Uri?>()
}


private fun limitsOf(pick: centraid.core.v1.PickBytes) = PickLimits(perFile = pick.max_bytes, total = pick.max_total_bytes)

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

private suspend fun pickedItems(
    context: Context,
    core: dev.centraid.core.CentraidCore,
    uris: List<android.net.Uri>,
    forChat: Boolean = false,
): ShellEffectResult {
    if (uris.isEmpty()) return ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
    return withContext(Dispatchers.IO) {
        try {
            val items = uris.map { uri ->
                val resolver = context.contentResolver
                val displayName = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                    if (cursor.moveToFirst()) cursor.getString(0) else null
                }.orEmpty()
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
    asking: PendingUiAsk<Int>,
    launch: (IntentSenderRequest) -> Unit,
): ShellEffectResult {
    if (request.items.isEmpty()) return ShellEffectResult(done = ShellDone())
    val entries = request.items.map { item ->
        if (item.os_ref.isBlank() || item.byte_size <= 0L) {
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        }
        val target = LibraryDeletion.target("image/*", item.os_ref)
            ?: LibraryDeletion.target("video/*", item.os_ref)
            ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNREADABLE))
        val collection = if (target.video) MediaStore.Video.Media.EXTERNAL_CONTENT_URI else MediaStore.Images.Media.EXTERNAL_CONTENT_URI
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
                asking.ask { launch(IntentSenderRequest.Builder(pending.intentSender).build()) } == android.app.Activity.RESULT_OK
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

/**
 * `PickBytes`: the chosen document's bytes, handed to Rust and kept nowhere here; a dismissal is a cancel.
 * A file over the importer's ceiling is not read: it answers `too_large`.
 */
private suspend fun pickBytes(context: Context, uri: android.net.Uri?, limits: PickLimits): EffectResult {
    uri ?: return EffectResult(bytes_picked = BytesPicked(cancelled = true))
    return withContext(Dispatchers.IO) {
        runCatching {
            val resolver = context.contentResolver
            val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            }.orEmpty()
            when (val read = limits.read(context, uri)) {
                is PickLimits.Read.Bytes ->
                    EffectResult(bytes_picked = BytesPicked(name = name, media_type = resolver.getType(uri).orEmpty(), content = read.bytes.toByteString()))
                PickLimits.Read.TooLarge -> failed(EffectReason.TOO_LARGE)
                PickLimits.Read.Unreadable -> failed(EffectReason.UNREADABLE)
            }
        }.getOrElse { failed(EffectReason.UNREADABLE) }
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

private fun hapticOf(kind: HapticKind): Int = when (kind) {
    HapticKind.HAPTIC_KIND_SELECTION -> HapticFeedbackConstants.CLOCK_TICK
    HapticKind.HAPTIC_KIND_SUCCESS ->
        if (android.os.Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.LONG_PRESS
    HapticKind.HAPTIC_KIND_ERROR ->
        if (android.os.Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS
    else -> HapticFeedbackConstants.LONG_PRESS
}
