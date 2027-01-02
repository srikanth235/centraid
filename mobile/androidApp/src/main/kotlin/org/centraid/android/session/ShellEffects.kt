package org.centraid.android.session

import android.content.pm.PackageManager
import android.Manifest
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentUris
import android.content.Context
import android.content.Intent
import android.database.ContentObserver
import android.net.Uri
import android.os.Build
import android.provider.CalendarContract
import android.provider.Settings
import androidx.core.content.FileProvider
import centraid.core.v1.VaultRestoreChosen
import centraid.core.v1.BackgroundStatus
import centraid.core.v1.CameraRoll
import centraid.core.v1.EffectDone
import centraid.core.v1.EffectFailed
import centraid.core.v1.EffectRequest
import centraid.core.v1.EffectResult
import centraid.core.v1.DeviceDelete
import centraid.core.v1.DeviceGet
import centraid.core.v1.DevicePut
import centraid.core.v1.DeviceRequest
import centraid.core.v1.Envelope
import centraid.core.v1.KeychainOp
import centraid.core.v1.KeychainValue
import centraid.core.v1.PassNoted
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.Request
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellGrant
import centraid.core.v1.FollowGrant
import centraid.core.v1.FollowRequest
import centraid.core.v1.FollowVerb
import org.centraid.android.backup.BackupNow
import org.centraid.android.backup.PassWork
import org.centraid.android.kit.ClipboardDeadline
import org.centraid.android.kit.EffectReason
import org.centraid.android.kit.ClipboardSensitivity
import org.centraid.android.kit.SecretStores
import org.centraid.android.kit.ChatModelStore
import org.centraid.android.kit.ModelFileTransfer
import org.centraid.android.kit.OwnerPrompt
import org.centraid.android.kit.effectAttempt
import org.centraid.android.screens.ShareCopyFailed
import org.centraid.android.screens.shareCopy
import org.centraid.android.notify.Notify
import org.centraid.core.CentraidCore
import org.centraid.core.CoreOutcome
import org.centraid.core.Screens
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.delay
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import org.centraid.android.kit.LibraryThumbnails
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okio.ByteString.Companion.encodeUtf8

internal interface UiHost {
    suspend fun perform(request: EffectRequest, answer: (EffectResult) -> Unit): EffectResult?
    suspend fun performShell(effect: ShellEffect): ShellEffectResult
    suspend fun followCameraRoll(askPermission: Boolean): FollowGrant
    suspend fun pickFollowFolder(): FollowFolderPick
    suspend fun askHealthPermissions(permissions: Set<String>): Set<String>
    suspend fun askStorePermission(system: String, askPermission: Boolean): Boolean
    suspend fun askMedia()
    suspend fun ask(permission: String): Boolean
    suspend fun askAny(permissions: List<String>): Boolean
}

internal data class FollowFolderPick(val grant: FollowGrant, val uri: String = "")

internal suspend fun performUiEffect(
    host: UiHost?,
    request: EffectRequest,
    answer: (EffectResult) -> Unit,
): EffectResult? {
    if (host == null) return EffectResult(failed = EffectFailed(reason = EffectReason.NO_WINDOW, cancelled = true))
    return host.perform(request, answer)
}

internal class ShellEffects(
    context: Context,
    private val core: CentraidCore,
    private val screens: Screens,
    private val scope: CoroutineScope,
) {
    private val context: Context = context.applicationContext

    enum class VaultIssue(val topic: String) {
        Damaged("vault.damaged"),
        MissingKey("vault.key-missing"),
        Unavailable("vault.unavailable"),
        PartialDamage("vault.partial-damage"),
        PartialUnavailable("vault.partial-unavailable"),
        ;

        /** Another vault is open beside the one that is not. */
        val partial get() = this == PartialDamage || this == PartialUnavailable
    }

    data class VaultPrompt(val issue: VaultIssue, val proceed: () -> Unit, val restoreCopy: (() -> Unit)? = null)

    private val pendingVault = MutableStateFlow<VaultPrompt?>(null)
    val vaultPrompt = pendingVault.asStateFlow()

    @Volatile var ui: UiHost? = null
    private val watchChanges = Mutex()
    private val watches = PhoneWatches(
        register = { uri, observer -> this.context.contentResolver.registerContentObserver(uri, true, observer) },
        unregister = this.context.contentResolver::unregisterContentObserver,
    )
    private val pendingWatchTriggers = ConcurrentHashMap.newKeySet<String>()

    private val thumbnails = MutableStateFlow<LibraryThumbnails?>(null)
    val photoThumbnails = thumbnails.asStateFlow()

    @Synchronized
    fun resetThumbnails(enabled: Boolean? = null) {
        val keep = enabled ?: (thumbnails.value != null)
        thumbnails.value?.close()
        thumbnails.value = if (keep) LibraryThumbnails() else null
    }

    @Synchronized
    private fun renewThumbnails() {
        thumbnails.value = thumbnails.value?.renewed()
    }

    private val observedReset = CoalescedRuns(scope, OBSERVED_RESET_GAP_MS) { renewThumbnails() }

    private val rollScan = RollScanGate(this.context.getSharedPreferences(RollScanGate.FILE, Context.MODE_PRIVATE))
    private val roomShellEffectPerformer = RoomShellEffectPerformer(::performShellVariant)

    private val browsing = GatewayBrowsing(this.context, scope)
    private val queues = EffectRequestQueues(scope) { request -> run(request) }
    private val libraryCursors = LibraryCursors()

    fun close() {
        watches.close()
        libraryCursors.closeReaders()
    }

    fun start() {
        org.centraid.android.kit.FilesToRead.removeAbandoned(context)
        ShareCopyCache.sweep(context)
        ShareCopyCache.captures(context).deleteRecursively()
        ShareCopyCache.edits(context).deleteRecursively()
        scope.launch {
            screens.views.collect { browsing.retain(screens.views.value.keys) }
        }
        scope.launch {
            screens.effects.collect { request ->
                queues.submit(request)
            }
        }
    }

    suspend fun performShell(effect: ShellEffect): ShellEffectResult = roomShellEffectPerformer.perform(effect)

    suspend fun performFollow(effect: ShellEffect, pending: PendingFolderGrant): FollowRequest {
        val read = requireNotNull(effect.store_read)
        suspend fun current() = effect.isCurrentRead { query ->
            val outcome = core.call(centraid.core.v1.Envelope(request = centraid.core.v1.Request(follow = query)))
            (outcome as? CoreOutcome.Answered)?.value?.response?.follow
        }
        fun cancelled() = FollowRequest(
            verb = FollowVerb.FOLLOW_VERB_PASS, system = read.system, ask_id = effect.effect_id,
            grant = FollowGrant.FOLLOW_GRANT_CANCELLED,
        )
        if (!current()) return cancelled()
        val activeUi = ui
        var healthGranted: Set<String>? = null
        var healthRefused = emptyList<String>()
        var healthBackgroundRefused = false
        var folderRefs = read.folder_refs
        var previousFolder: String? = null
        val pickedFolder = if (read.system == "files" && read.ask_permission) activeUi?.pickFollowFolder()
            ?: FollowFolderPick(FollowGrant.FOLLOW_GRANT_UNAVAILABLE) else null
        val grant = when (read.system) {
            "camera_roll" -> activeUi?.followCameraRoll(read.ask_permission)
                ?: existingStoreGrant(context, "camera_roll")
            "contacts" -> {
                if (activeUi == null) {
                    existingStoreGrant(context, "contacts")
                } else if (activeUi.askStorePermission("contacts", read.ask_permission)) {
                    FollowGrant.FOLLOW_GRANT_GRANTED
                } else {
                    FollowGrant.FOLLOW_GRANT_REFUSED
                }
            }
            "calendar" -> {
                if (activeUi == null) {
                    existingStoreGrant(context, "calendar")
                } else if (activeUi.askStorePermission("calendar", read.ask_permission)) {
                    FollowGrant.FOLLOW_GRANT_GRANTED
                } else {
                    FollowGrant.FOLLOW_GRANT_REFUSED
                }
            }
            "files" -> when {
                read.ask_permission && pickedFolder?.grant != FollowGrant.FOLLOW_GRANT_GRANTED ->
                    pickedFolder?.grant ?: FollowGrant.FOLLOW_GRANT_UNAVAILABLE
                read.ask_permission -> {
                    val pickedUri = pickedFolder!!.uri.takeIf(String::isNotBlank)?.let(Uri::parse)
                    val picked = pickedUri?.let { uri ->
                        currentCoroutineContext().ensureActive()
                        withContext(NonCancellable) {
                            FollowFolderGrants.create(context, core, uri, read.folder_refs, ::current)?.also { selection ->
                                pending.track(selection.ref, read.folder_refs) { ref ->
                                    val discarded = effectAttempt {
                                        FollowFolderGrants.release(context, core, ref, remember = false)
                                    }.getOrDefault(false)
                                    if (!discarded) {
                                        android.util.Log.w("Centraid", "Unable to discard a provisional folder grant")
                                    }
                                }
                            }
                        }
                    }
                    when {
                        picked == null -> FollowGrant.FOLLOW_GRANT_UNAVAILABLE
                        picked.ref in read.folder_refs -> FollowGrant.FOLLOW_GRANT_CANCELLED
                        else -> {
                            folderRefs = listOf(picked.ref)
                            previousFolder = picked.previousRef
                            FollowGrant.FOLLOW_GRANT_GRANTED
                        }
                    }
                }
                else -> FollowGrant.FOLLOW_GRANT_GRANTED
            }
            "health" -> {
                if (!HealthFollowReader.available(context)) {
                    FollowGrant.FOLLOW_GRANT_UNAVAILABLE
                } else {
                    val requested = HealthFollowReader.permissions(read)
                    healthGranted = if (read.ask_permission) {
                        ui?.let { HealthFollowReader.ask(requested, it::askHealthPermissions) }
                    } else {
                        HealthFollowReader.granted(context)
                    }
                    val permissionsGranted = healthGranted
                    if (permissionsGranted != null) {
                        healthRefused = HealthFollowReader.refusedTypes(read, permissionsGranted)
                        healthBackgroundRefused = HealthFollowReader.backgroundRefused(read, permissionsGranted)
                    }
                    when {
                        permissionsGranted == null -> FollowGrant.FOLLOW_GRANT_UNAVAILABLE
                        permissionsGranted.intersect(requested).none {
                            it != androidx.health.connect.client.permission.HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND
                        } ->
                            FollowGrant.FOLLOW_GRANT_REFUSED
                        permissionsGranted.containsAll(requested) -> FollowGrant.FOLLOW_GRANT_GRANTED
                        else -> FollowGrant.FOLLOW_GRANT_LIMITED
                    }
                }
            }
            "reminders" -> FollowGrant.FOLLOW_GRANT_UNAVAILABLE
            else -> FollowGrant.FOLLOW_GRANT_UNAVAILABLE
        }
        // The permission sheet may have outlived the connection or its owner.
        if (read.ask_permission && grantAllowsSnapshot(read.system, grant) && !current()) return cancelled()
        val mediaAtStart = if (read.system == "camera_roll") context.grantedMedia() else emptySet()
        var answerGrant = grant
        val snapshot = try {
            when {
                !grantAllowsSnapshot(read.system, grant) -> ""
                read.system == "contacts" -> withContext(Dispatchers.IO) { FollowReaders.contacts(context, core) }
                read.system == "calendar" -> withContext(Dispatchers.IO) {
                    FollowReaders.calendar(context, read, java.time.ZoneId.systemDefault())
                }
                read.system == "files" -> withContext(Dispatchers.IO) {
                    FollowReaders.files(context, core, read, folderRefs, previousFolder)
                }
                read.system == "camera_roll" -> withContext(Dispatchers.IO) {
                    val gone = rollScan.gone(
                        ask = effect.effect_id,
                        vault = read.vault_id,
                        fullAccess = grant == FollowGrant.FOLLOW_GRANT_GRANTED && RollDeletions.hasFullAccess(context),
                        marker = { RollDeletions.libraryMarker(context) },
                    ) { start -> RollDeletions.scan(context, core, start) }
                    CameraRollFollowReader.read(context, read.cursor, gone, limited = grant == FollowGrant.FOLLOW_GRANT_LIMITED)
                }
                read.system == "health" -> withContext(Dispatchers.IO) {
                    HealthFollowReader.read(context, read, requireNotNull(healthGranted)).also { answerGrant = it.grant }.inputJson
                }
                else -> ""
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            android.util.Log.w("Centraid", "follow read failed: ${read.system}", failure)
            // A provider failure is not an empty snapshot. Tell core this pass
            // could not be read so it cannot retire rows based on missing data.
            answerGrant = FollowGrant.FOLLOW_GRANT_UNAVAILABLE
            ""
        }
        val answer = FollowRequest(
            verb = FollowVerb.FOLLOW_VERB_PASS,
            system = read.system,
            ask_id = effect.effect_id,
            grant = answerGrant,
            input_json = snapshot,
            refused = healthRefused,
            background_refused = healthBackgroundRefused,
        )
        val checked = when {
            !grantAllowsSnapshot(read.system, answerGrant) -> answer
            read.system == "contacts" || read.system == "calendar" ->
                answer.checkedAgainst(existingStoreGrant(context, read.system))
            read.system == "camera_roll" -> {
                val now = context.grantedMedia()
                answer.checkedAgainst(mediaGrant(now), lostPermission = !now.containsAll(mediaAtStart))
            }
            read.system == "health" -> {
                val used = requireNotNull(healthGranted).intersect(HealthFollowReader.permissions(read))
                val now = HealthFollowReader.granted(context)
                answer.checkedAgainst(answerGrant, lostPermission = now == null || !now.containsAll(used))
            }
            else -> answer
        }
        return org.centraid.core.ShellEffectAnswers.coreAnswer(effect, checked)
    }

    fun followAccepted(answer: FollowRequest) {
        if (answer.system != "camera_roll") return
        if (answer.grant != FollowGrant.FOLLOW_GRANT_GRANTED) resetThumbnails()
        if (rollScan.accepted(answer.ask_id, answer.grant == FollowGrant.FOLLOW_GRANT_GRANTED)) {
            scope.launch { triggerFollow("camera_roll") }
        }
    }

    fun forgetRollScan() = rollScan.forget()

    suspend fun observeStoreAccess() {
        val access = allowedStores { existingStoreGrant(context, it) }.toMutableMap()
        if (!HealthFollowReader.granted(context).isNullOrEmpty()) access["health"] = FollowGrant.FOLLOW_GRANT_GRANTED
        if (access.isEmpty()) return
        core.call(centraid.core.v1.Envelope(
            request = centraid.core.v1.Request(follow = FollowRequest(
                verb = FollowVerb.FOLLOW_VERB_OBSERVE_ACCESS,
                access = access,
            )),
        ))
    }

    private suspend fun triggerFollow(system: String) {
        core.call(centraid.core.v1.Envelope(
            request = centraid.core.v1.Request(follow = FollowRequest(
                verb = centraid.core.v1.FollowVerb.FOLLOW_VERB_TRIGGER,
                system = system,
            )),
        ))
    }

    private suspend fun performShellVariant(effect: ShellEffect): ShellEffectResult {
        val outcome = when {
            effect.pin_widget != null -> {
                if (org.centraid.android.glance.MemberWidgets.pin(context, effect.pin_widget!!)) {
                    ShellEffectResult(done = ShellDone())
                } else {
                    ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
                }
            }
            effect.open_settings != null -> {
                if (effect.open_settings!!.choose) {
                    val page = ui ?: return ShellEffectResult(
                        effect_id = effect.effect_id,
                        failed = ShellFailed(reason = EffectReason.NO_WINDOW),
                    )
                    page.askMedia()
                    return ShellEffectResult(effect_id = effect.effect_id, done = ShellDone())
                }
                val system = effect.open_settings!!.system
                val intent = settingsIntent(system, context.packageName)
                val opened = start(intent)
                if (opened.done == null && system == "screen_lock") {
                    asShell(start(Intent(Settings.ACTION_SETTINGS)))
                } else if (opened.done == null && intent.action != Settings.ACTION_APPLICATION_DETAILS_SETTINGS) {
                    asShell(start(appDetailsIntent(context.packageName)))
                } else {
                    asShell(opened)
                }
            }
            effect.open_url != null -> {
                val address = effect.open_url!!.url
                if (phoneOpenable(address)) {
                    openAddress(Uri.parse(address))
                } else {
                    ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNSUPPORTED))
                }
            }
            effect.clipboard_copy != null -> copyToClipboard(effect.clipboard_copy!!)
            effect.permission_status != null -> permissionStatus(effect.permission_status!!.kind)
            effect.current_location != null -> {
                val request = effect.current_location!!
                val result = currentLocation(
                    context,
                    request,
                    OwnerPrompt.resumed,
                    openSettings = { start(appDetailsIntent(context.packageName)) },
                ) { ui?.askAny(it) }
                if (request.ask_permission) {
                    scope.launch { Notify.launched(context, core) { ui?.ask(Manifest.permission.POST_NOTIFICATIONS) } }
                }
                result
            }
            effect.phone_watch != null -> phoneWatch(
                effect.phone_watch!!.system,
                effect.phone_watch!!.on,
                effect.phone_watch!!.folder_refs,
            )
            effect.release_grant != null -> releaseGrant(effect.release_grant!!.ref)
            effect.open_screen != null ->
                ui?.performShell(effect) ?: ShellEffectResult(failed = ShellFailed(reason = EffectReason.NO_WINDOW))
            effect.share != null -> share(effect.share!!)
            effect.model_download != null -> {
                val transfer = effect.model_download!!.transfer
                if (transfer == null) {
                    ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
                } else {
                    when (ModelFileTransfer.downloadOutcome(context, transfer)) {
                        ModelFileTransfer.Outcome.KEPT -> ShellEffectResult(done = ShellDone())
                        ModelFileTransfer.Outcome.PAUSED ->
                            ShellEffectResult(failed = ShellFailed(reason = EffectReason.CANCELLED, cancelled = true))
                        ModelFileTransfer.Outcome.FAILED -> ShellEffectResult(failed = ShellFailed(reason = EffectReason.FAILED))
                    }
                }
            }
            effect.model_download_pause != null -> {
                val pause = effect.model_download_pause!!
                ModelFileTransfer.pause(pause.models_dir, pause.name)
                ShellEffectResult(done = ShellDone())
            }
            effect.delete_model_file != null -> {
                val gone = effect.delete_model_file!!
                if (ChatModelStore.deleteFile(context, gone.models_dir, gone.file_name)) {
                    ShellEffectResult(done = ShellDone())
                } else {
                    ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
                }
            }
            else -> ui?.performShell(effect) ?: ShellEffectResult(failed = ShellFailed(reason = EffectReason.NO_WINDOW))
        }
        return outcome.copy(effect_id = effect.effect_id)
    }

    private fun asShell(result: EffectResult) = when {
        result.done != null -> ShellEffectResult(done = ShellDone())
        else -> ShellEffectResult(failed = ShellFailed(reason = result.failed?.reason ?: EffectReason.FAILED))
    }

    private suspend fun openAddress(address: Uri): ShellEffectResult {
        val uid = calendarUid(address)
        val target = if (uid != null) {
            val row = withContext(Dispatchers.IO) {
                calendarRowOf({ u, p, sel, args, sort -> context.contentResolver.query(u, p, sel, args, sort) }, uid)
            }
                ?: return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
            ContentUris.withAppendedId(CalendarContract.Events.CONTENT_URI, row)
        } else {
            address
        }
        return asShell(start(Intent(Intent.ACTION_VIEW, target)))
    }

    private suspend fun copyToClipboard(copy: centraid.core.v1.ShellClipboardCopy): ShellEffectResult {
        if (copy.clear_owned) {
            withContext(Dispatchers.Main) { ClipboardDeadline.clearOwned(context, copy.owner_vault_id) }
            return ShellEffectResult(done = ShellDone())
        }
        val manager = clipboard()
        val leaseId = ClipboardDeadline.newLeaseId(copy.owner_vault_id, copy.lease_s * 1000L)
        val clip = ClipData.newPlainText("", copy.text)
        ClipboardDeadline.markOwnedClip(clip, leaseId)
        if (copy.sealed_) ClipboardSensitivity.mark(clip)
        val issuedAt = try {
            withContext(Dispatchers.Main) {
                val now = System.currentTimeMillis()
                manager.setPrimaryClip(clip)
                now
            }
        } catch (cancelled: CancellationException) {
            if (leaseId.isNotBlank()) withContext(NonCancellable + Dispatchers.Main) {
                ClipboardDeadline.clearClipIfLeaseMatches(context, leaseId)
            }
            throw cancelled
        } catch (_: Exception) {
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
        }
        val persisted = try {
            withContext(Dispatchers.IO) {
                ClipboardDeadline.persist(
                    context,
                    copy.text,
                    copy.lease_s * 1000L,
                    copy.owner_vault_id,
                    leaseId,
                    issuedAt,
                )
            }
        } catch (cancelled: CancellationException) {
            if (leaseId.isNotBlank()) withContext(NonCancellable + Dispatchers.Main) {
                ClipboardDeadline.clearClipIfLeaseMatches(context, leaseId)
            }
            throw cancelled
        } catch (_: Exception) {
            false
        }
        if (!persisted) {
            if (leaseId.isNotBlank()) withContext(Dispatchers.Main) {
                ClipboardDeadline.clearClipIfLeaseMatches(context, leaseId)
            }
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
        }
        val activated = withContext(Dispatchers.Main) {
            if (leaseId.isBlank()) {
                ClipboardDeadline.activate(context)
                true
            } else {
                ClipboardDeadline.activate(context, copy.owner_vault_id, leaseId)
            }
        }
        if (!activated) {
            withContext(Dispatchers.Main) { ClipboardDeadline.clearClipIfLeaseMatches(context, leaseId) }
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNWRITABLE))
        }
        return ShellEffectResult(done = ShellDone())
    }

    private fun permissionStatus(kind: String): ShellEffectResult =
        ShellEffectResult(grant = ShellGrant(grant = existingStoreGrant(context, kind)))

    private suspend fun phoneWatch(system: String, on: Boolean, folderRefs: List<String>): ShellEffectResult = watchChanges.withLock {
        if (!on && system == "camera_roll") resetThumbnails()
        watches.remove(system)
        if (on) {
            val uris = when (system) {
                "contacts" -> listOf(android.provider.ContactsContract.Contacts.CONTENT_URI)
                "calendar" -> listOf(android.provider.CalendarContract.Events.CONTENT_URI)
                "camera_roll" -> listOf(
                    android.provider.MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                    android.provider.MediaStore.Video.Media.EXTERNAL_CONTENT_URI,
                )
                "files" -> {
                    val held = context.contentResolver.persistedUriPermissions
                        .filter { it.isReadPermission }.mapTo(mutableSetOf()) { it.uri }
                    folderRefs.mapNotNull { ref ->
                        effectAttempt { FollowFolderGrants.resolve(core, ref) }.getOrNull()?.takeIf { it in held }
                    }
                }
                // Health Connect 1.1 has no shell notification registration API; the core still
                // requests a fresh read whenever the app comes forward.
                else -> return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
            }
            if (uris.isEmpty()) return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
            val watching = watches.start(system, uris, independent = system == "files") {
                if (system == "camera_roll") {
                    rollScan.changed()
                    observedReset.ask()
                }
                if (pendingWatchTriggers.add(system)) scope.launch {
                    try {
                        triggerFollow(system)
                    } finally {
                        pendingWatchTriggers.remove(system)
                    }
                }
            }
            if (!watching) return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
        }
        ShellEffectResult(done = ShellDone())
    }

    private suspend fun releaseGrant(ref: String): ShellEffectResult {
        val released = effectAttempt { FollowFolderGrants.release(context, core, ref) }.getOrDefault(false)
        return if (released) ShellEffectResult(done = ShellDone())
        else ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    }

    private suspend fun share(share: centraid.core.v1.ShellShare): ShellEffectResult {
        val text = share.items.map { it.text }.filter(String::isNotEmpty).joinToString("\n\n")
        val files = share.items.filter { it.path.isNotEmpty() || it.os_ref.isNotEmpty() }
        val folder = if (files.isEmpty()) null else ShareCopyCache.create(context)
        val staged = try {
            withContext(Dispatchers.IO) {
                files.mapIndexed { index, item -> shareCopy(context, item, File(requireNotNull(folder), "$index")) }
            }
        } catch (cancelled: CancellationException) {
            folder?.let(ShareCopyCache::discard)
            throw cancelled
        } catch (failed: ShareCopyFailed) {
            folder?.let(ShareCopyCache::discard)
            return ShellEffectResult(failed = ShellFailed(reason = failed.reason))
        }
        if (text.isEmpty() && staged.isEmpty()) {
            folder?.let(ShareCopyCache::discard)
            return ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
        }
        val uris = ArrayList(staged.map { file ->
            FileProvider.getUriForFile(context, context.packageName + ".photocopies", file)
        })
        val types = files.map { it.media_type }.distinct()
        val send = if (staged.size > 1) Intent(Intent.ACTION_SEND_MULTIPLE) else Intent(Intent.ACTION_SEND)
        send.type = when {
            staged.isEmpty() -> "text/plain"
            types.size == 1 -> types.single().ifEmpty { "*/*" }
            else -> "*/*"
        }
        if (text.isNotEmpty()) send.putExtra(Intent.EXTRA_TEXT, text)
        if (staged.isNotEmpty()) {
            if (staged.size == 1) send.putExtra(Intent.EXTRA_STREAM, uris.single())
            else send.putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
            send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        if (share.subject.isNotEmpty()) send.putExtra(Intent.EXTRA_SUBJECT, share.subject)
        return try {
            folder?.let(ShareCopyCache::retain)
            asShell(start(Intent.createChooser(send, share.subject.ifEmpty { null })))
        } catch (cancelled: CancellationException) {
            folder?.let(ShareCopyCache::discard)
            throw cancelled
        } catch (_: Exception) {
            folder?.let(ShareCopyCache::discard)
            ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
        }
    }

    fun shareReturned() {
        ShareCopyCache.sweep(context, clearRetained = true)
    }

    fun backgrounded() {
        resetThumbnails(false)
        // Preserve directories leased to the current share target, and sweep only abandoned copies.
        ShareCopyCache.sweep(context)
    }

    private suspend fun run(request: EffectRequest) {
        val answer: (EffectResult) -> Unit = { result -> scope.launch { screens.answer(request, result) } }
        val result = try {
            effectAttempt { perform(request, answer) }
                .getOrElse { failed(EffectReason.FAILED) }
        } catch (cancelled: CancellationException) {
            currentCoroutineContext().ensureActive()
            EffectResult(failed = EffectFailed(reason = EffectReason.CANCELLED, cancelled = true))
        }
        if (result != null) screens.answer(request, result)
    }

    private suspend fun streamLibrary(stream: centraid.core.v1.StreamLibrary): EffectResult {
        var landed = 0
        var progressedBytes = 0L
        coroutineScope {
            var previews: Job? = null
            for (need in stream.needs) {
                rollScan.forget()
                if (need.derivatives_only) {
                    val staged = withContext(Dispatchers.IO) {
                        LibraryRoll.derivatives(context, core, centraid.core.v1.LibraryDerivatives(
                            ref = need.os_ref, for_hash = need.content_hash, tiers = listOf("thumb", "preview"),
                        ), ownerVaultId = stream.vault_id, version = need.version_token)
                    }
                    if (staged) landed += 1
                    else Stage.failed(core, stream.vault_id, need.source_key, need.version_token, need.paired_role, need.content_hash)
                    continue
                }
                val ask = centraid.core.v1.LibraryStage(
                    ref = need.os_ref, media_type = need.media_type, byte_size = need.size, allow_network = need.allow_network,
                    source_key = need.source_key, version_token = need.version_token, paired_role = need.paired_role,
                    resume_offset = need.resume_offset, prefix_hash = need.prefix_hash, boundary_hash = need.boundary_hash,
                    quantum_bytes = need.quantum_bytes, stream_lane = need.stream_lane,
                )
                val result = try { withContext(Dispatchers.IO) {
                    if (ask.stream_lane in 0..2 && ask.quantum_bytes > 0) {
                        LibraryRoll.retainedStage(context, core, ask, stream.vault_id, need.content_hash, libraryCursors)
                    } else if (ask.stream_lane == 0 && ask.quantum_bytes == 0L) {
                        LibraryRoll.stage(context, core, ask, ownerVaultId = stream.vault_id)
                    } else LibraryStageOutcome(ready = false)
                } } catch (cancelled: CancellationException) { throw cancelled }
                catch (_: Exception) { LibraryStageOutcome(ready = false) }
                rollScan.forget()
                progressedBytes += result.progressedBytes
                if (result.yielded) break
                if (result.ready && (need.content_hash.isEmpty() || result.contentHash == need.content_hash)) {
                    landed += 1
                    if (LibraryRoll.previewsOwed(need.source_key, need.paired_role, result.derivativesHeld)) {
                        previews?.join()
                        previews = launch(Dispatchers.IO) {
                            effectAttempt {
                                LibraryRoll.derivatives(context, core, centraid.core.v1.LibraryDerivatives(
                                    ref = need.os_ref, for_hash = result.contentHash, tiers = listOf("thumb", "preview"),
                                ), ownerVaultId = stream.vault_id, version = need.version_token)
                            }
                        }
                    }
                } else {
                    libraryCursors.invalidate(LibraryCursors.key(stream.vault_id, need.source_key, need.os_ref,
                        need.version_token, need.paired_role, need.content_hash), allRoles = need.source_key.isNotEmpty())
                    Stage.failed(core, stream.vault_id, need.source_key, need.version_token, need.paired_role, need.content_hash)
                }
            }
        }
        return EffectResult(library_streamed = centraid.core.v1.LibraryStreamed(landed = landed, progressed_bytes = progressedBytes))
    }

    private suspend fun perform(request: EffectRequest, answer: (EffectResult) -> Unit): EffectResult? {
        val effect = request.effect ?: return failed(EffectReason.UNSUPPORTED)
        val done = EffectResult(done = EffectDone())
        return when {
            effect.secrets != null -> EffectResult(secrets = withContext(Dispatchers.IO) { SecretStores.run(context, effect.secrets!!) })
            effect.synced_probe != null -> EffectResult(synced_status = SecretStores.probe(context))
            effect.keychain != null -> withContext(Dispatchers.IO) { keychain(effect.keychain!!) }
            effect.schedule_windows != null ->
                EffectResult(windows_scheduled = PassWork.schedule(context, effect.schedule_windows!!.windows))
            effect.pass_window_done != null -> {
                PassWork.windowDone(effect.pass_window_done!!.window, effect.pass_window_done!!.drained)
                EffectResult(pass_noted = PassNoted())
            }
            effect.schedule_notifications != null -> EffectResult(
                notifications_scheduled = withContext(Dispatchers.IO) {
                    Notify.schedule(context, effect.schedule_notifications!!) { ui?.ask(Manifest.permission.POST_NOTIFICATIONS) }
                },
            )
            effect.open_notification_settings != null -> start(
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName),
            )
            effect.long_run != null -> {
                if (effect.long_run!!.start) BackupNow.start(context, effect.long_run!!.title, effect.long_run!!.channel_name) else BackupNow.stop(context)
                EffectResult(pass_noted = PassNoted())
            }
            effect.background_probe != null -> PassWork.registered?.let {
                EffectResult(background_status = BackgroundStatus(registered = it))
            } ?: failed(EffectReason.NO_WINDOW)
            effect.camera_roll != null -> cameraRoll(effect.camera_roll!!)
            effect.stream_library != null -> streamLibrary(effect.stream_library!!)
            effect.browse_gateways != null ->
                if (request.instance !in screens.views.value) {
                    done
                } else {
                    browsing.perform(request.instance, effect.browse_gateways!!, answer)
                }
            effect.clipboard_clear_owned != null -> {
                withContext(Dispatchers.Main) {
                    ClipboardDeadline.clearOwned(context, effect.clipboard_clear_owned!!.vault_id)
                }
                done
            }
            effect.open_url != null -> start(Intent(Intent.ACTION_VIEW, Uri.parse(effect.open_url!!.url)))
            effect.share != null -> {
                val share = effect.share!!
                val send = Intent(Intent.ACTION_SEND).apply {
                    type = "text/plain"
                    putExtra(Intent.EXTRA_TEXT, listOf(share.text, share.url).filter { it.isNotEmpty() }.joinToString("\n"))
                    if (share.subject.isNotEmpty()) putExtra(Intent.EXTRA_SUBJECT, share.subject)
                }
                start(Intent.createChooser(send, share.subject.ifEmpty { null }))
            }
            effect.announce != null -> {
                val issue = VaultIssue.entries.firstOrNull { it.topic == effect.announce!!.topic } ?: return done
                lateinit var prompt: VaultPrompt
                val settle = { result: EffectResult -> if (pendingVault.compareAndSet(prompt, null)) answer(result) }
                prompt = VaultPrompt(
                    issue,
                    proceed = { settle(done) },
                    restoreCopy = if (issue == VaultIssue.Unavailable) {
                        {
                            rollScan.forget()
                            settle(EffectResult(vault_restore_chosen = VaultRestoreChosen()))
                        }
                    } else {
                        null
                    },
                )
                pendingVault.value = prompt
                if (!issue.partial) withContext(Dispatchers.IO) { AppSession.vaultUnread(context) }
                null
            }
            effect.select_tab != null -> done
            else -> performUiEffect(ui, request, answer)
        }
    }

    private suspend fun cameraRoll(roll: CameraRoll): EffectResult = when (roll.action) {
        CameraRoll.Action.ACTION_OPEN_SETTINGS -> start(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)),
        )
        CameraRoll.Action.ACTION_MANAGE_SELECTION -> {
            ui?.askMedia()
            EffectResult(done = EffectDone())
        }
        else -> failed(EffectReason.UNSUPPORTED)
    }

    private fun keychain(op: KeychainOp): EffectResult = performKeychain(
        op = op,
        read = { SecretStores.read(context, op.key) },
        write = { value -> SecretStores.write(context, op.key, value) },
    )

    private fun start(intent: Intent): EffectResult = try {
        context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        EffectResult(done = EffectDone())
    } catch (_: ActivityNotFoundException) {
        failed(EffectReason.UNAVAILABLE)
    } catch (_: SecurityException) {
        failed(EffectReason.UNAVAILABLE)
    }

    private fun clipboard(): ClipboardManager = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    private fun failed(reason: String) = EffectResult(failed = EffectFailed(reason = reason))
}

private const val CALENDAR_AUTHORITY = "com.android.calendar"

private fun appDetailsIntent(packageName: String) =
    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null))

internal fun settingsIntent(system: String, packageName: String): Intent = when {
    system == "location_services" -> Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS)
    system == "screen_lock" -> Intent(Settings.ACTION_SECURITY_SETTINGS)
    system == "autofill" && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O ->
        Intent(Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE, Uri.fromParts("package", packageName, null))
    system == "exact_alarms" && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
        Intent(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, Uri.fromParts("package", packageName, null))
    system == "notifications" ->
        Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName)
    else -> appDetailsIntent(packageName)
}

/** The row of the phone Calendar event with this iCalendar UID, or null when it is gone or unreadable. */
internal fun calendarRowOf(query: PhoneStoreQuery, uid: String): Long? = try {
    query(
        CalendarContract.Events.CONTENT_URI,
        arrayOf(CalendarContract.Events._ID),
        "${CalendarContract.Events.UID_2445} = ? AND ${CalendarContract.Events.DELETED} = 0",
        arrayOf(uid),
        null,
    )?.use { if (it.moveToFirst()) it.getLong(0) else null }
} catch (_: SecurityException) {
    null
}

/** The addresses a room may open in the phone's own apps: the web, Mail, and Calendar's events. */
/** The event a calendar address names. `tel:`, `sms:` and `mailto:` throw when asked for a query. */
internal fun calendarUid(address: Uri): String? =
    if (address.authority == CALENDAR_AUTHORITY) address.getQueryParameter("uid") else null

internal fun closedSchemes(packages: PackageManager): List<String> = listOf("tel", "sms", "mailto").filter { scheme ->
    Intent(Intent.ACTION_VIEW, Uri.parse("$scheme:0")).resolveActivity(packages) == null
}

internal fun phoneOpenable(address: String): Boolean {
    // A phone number keeps its spaces, which `java.net.URI` refuses.
    if (address.substringBefore(':', "").lowercase() in setOf("tel", "sms")) return true
    val uri = runCatching { java.net.URI(address) }.getOrNull() ?: return false
    return when (uri.scheme?.lowercase()) {
        "https", "http", "mailto" -> true
        "content" -> uri.authority == CALENDAR_AUTHORITY
        else -> false
    }
}

internal fun performKeychain(
    op: KeychainOp,
    read: () -> String?,
    write: (String) -> Boolean,
): EffectResult = effectAttempt {
    require(op.key.isNotBlank())
    when (op.op) {
        KeychainOp.Op.OP_GET -> {
            val value = read()
            require(value == null || value.isNotEmpty())
            EffectResult(keychain = KeychainValue(found = value != null, value_ = value.orEmpty().encodeUtf8()))
        }
        KeychainOp.Op.OP_SET, KeychainOp.Op.OP_DELETE -> {
            val value = if (op.op == KeychainOp.Op.OP_DELETE) {
                ""
            } else {
                op.value_.toByteArray().decodeToString(throwOnInvalidSequence = true)
            }
            if (write(value)) EffectResult(done = EffectDone())
            else EffectResult(failed = EffectFailed(reason = EffectReason.UNWRITABLE))
        }
        else -> EffectResult(failed = EffectFailed(reason = EffectReason.UNAVAILABLE))
    }
}.getOrElse {
    EffectResult(failed = EffectFailed(reason = if (op.op == KeychainOp.Op.OP_GET) EffectReason.UNREADABLE else EffectReason.UNWRITABLE))
}

internal fun grantAllowsSnapshot(system: String, grant: FollowGrant): Boolean =
    grant == FollowGrant.FOLLOW_GRANT_GRANTED ||
        ((system == "health" || system == "camera_roll") && grant == FollowGrant.FOLLOW_GRANT_LIMITED)

/** One observer per store. Unregistering it releases all of that store's URI registrations. */
internal class PhoneWatches(
    private val register: (Uri, ContentObserver) -> Unit,
    private val unregister: (ContentObserver) -> Unit,
) {
    private val active = ConcurrentHashMap<String, ContentObserver>()
    private var closed = false

    @Synchronized
    fun remove(system: String) {
        active.remove(system)?.let { effectAttempt { unregister(it) } }
    }

    @Synchronized
    fun start(system: String, uris: List<Uri>, independent: Boolean = false, changed: () -> Unit): Boolean {
        if (closed) return false
        val observer = object : ContentObserver(null) {
            override fun onChange(selfChange: Boolean) {
                if (active[system] === this) changed()
            }
        }
        return try {
            // A folder has its own grant. A provider failure for one must not
            // unregister the other folders or disable media permission checks.
            var registered = false
            for (uri in uris.distinct()) {
                if (independent) {
                    if (effectAttempt { register(uri, observer) }.isFailure) continue
                } else {
                    register(uri, observer)
                }
                registered = true
            }
            if (!registered) return false
            active[system] = observer
            true
        } finally {
            if (active[system] !== observer) effectAttempt { unregister(observer) }
        }
    }

    @Synchronized
    fun close() {
        closed = true
        active.keys.toList().forEach(::remove)
    }
}

internal class EffectRequestQueues(
    private val scope: CoroutineScope,
    private val perform: suspend (EffectRequest) -> Unit,
) {
    private val perInstance = ConcurrentHashMap<Long, Channel<EffectRequest>>()
    private val clipboard = Channel<EffectRequest>(Channel.UNLIMITED)

    init {
        scope.launch { for (request in clipboard) perform(request) }
    }

    suspend fun submit(request: EffectRequest) {
        val effect = request.effect
        if (effect?.model_download != null || effect?.owner_check?.cancel == true) {
            scope.launch { perform(request) }
        } else if (effect?.clipboard_clear_owned != null) {
            clipboard.send(request)
        } else {
            queueOf(request.instance).send(request)
        }
    }

    private fun queueOf(instance: Long): Channel<EffectRequest> = perInstance.getOrPut(instance) {
        Channel<EffectRequest>(Channel.UNLIMITED).also { queue ->
            scope.launch { for (request in queue) perform(request) }
        }
    }
}

private const val OBSERVED_RESET_GAP_MS = 500L

/** Runs [action] at once, then at most once per [gapMs]; asks made in between end in one run. */
internal class CoalescedRuns(scope: CoroutineScope, gapMs: Long, action: () -> Unit) {
    private val asks = Channel<Unit>(Channel.CONFLATED)

    init {
        scope.launch {
            for (ask in asks) {
                action()
                delay(gapMs)
            }
        }
    }

    fun ask() {
        asks.trySend(Unit)
    }
}
