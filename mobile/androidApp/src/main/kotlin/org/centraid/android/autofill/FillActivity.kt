package org.centraid.android.autofill

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.IntentSender
import android.os.Build
import android.os.Bundle
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.annotation.RequiresApi
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.IntentCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import centraid.core.v1.LockerFillAsk
import centraid.core.v1.LockerFillBox
import centraid.core.v1.LockerFillEnd
import centraid.core.v1.LockerFillRequest
import centraid.core.v1.RoomDismissed
import centraid.core.v1.RoomEvent
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellFailed
import centraid.core.v1.ShellFillAnswer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.centraid.android.kit.EffectReason
import org.centraid.android.kit.OwnerPrompt
import org.centraid.android.kit.SecureHolds
import org.centraid.android.kit.checkOwner
import org.centraid.android.room.LocalNotice
import org.centraid.android.room.RoomClient
import org.centraid.android.room.RoomView
import org.centraid.android.session.AppSession
import org.centraid.android.theme.CentraidTheme
import org.centraid.android.theme.LastAppearance

/** A box to fill, as the system names it. */
internal class FillBox(val id: AutofillId, val kind: LockerFillBox)

/**
 * LOCKER'S PAGE OVER ANOTHER APP (#1301): one ask, from the owner check to the one answer. It draws the room
 * the core names and hands the answer to Android. Leaving it ends the ask, and nothing is filled.
 */
public class FillActivity : FragmentActivity() {
    private var session by mutableStateOf<AppSession.Open?>(null)
    private var rooms by mutableStateOf<RoomClient?>(null)
    private var room = ""
    private var answered = false
    private val passkeys by lazy { if (Build.VERSION.SDK_INT >= PasskeyPage.FIRST_SDK) PasskeyPage.of(this) else null }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SecureHolds.take(window)
        enableEdgeToEdge()
        setResult(RESULT_CANCELED)
        lifecycleScope.launch { start() }
        setContent {
            val appearance = session?.rooms?.appearance?.collectAsStateWithLifecycle()?.value
                ?: LastAppearance.read(this)
            val dark = when (appearance) {
                RoomClient.APPEARANCE_DARK -> true
                RoomClient.APPEARANCE_LIGHT -> false
                else -> isSystemInDarkTheme()
            }
            CentraidTheme(dark = dark) {
                rooms?.let { client ->
                    val shown = client.tabs.collectAsStateWithLifecycle().value[TAB]
                    val notice by client.notice.collectAsStateWithLifecycle()
                    shown?.room?.let { page ->
                        key(shown.instance) {
                            CompositionLocalProvider(LocalNotice provides notice) {
                                RoomView(
                                    room = page,
                                    onTap = { act { client.tap(shown.instance, it) } },
                                    onChange = { act { client.change(shown.instance, it) } },
                                    onDismissed = {
                                        act { client.send(shown.instance, RoomEvent(dismissed = RoomDismissed())) }
                                    },
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    private fun act(work: suspend () -> Unit) {
        session?.scope?.launch { work() }
    }

    private suspend fun start() {
        if (!hasVault(this)) return finish()
        RoomClient.biometry = OwnerPrompt.biometryWord(this)
        withContext(NonCancellable) {
            AppSession.acquire(applicationContext)?.let { if (isDestroyed) AppSession.release() else session = it }
        }
        val open = session ?: return finish()
        val named = asked(open)?.let { open.askLocker(it) }?.room.orEmpty()
        if (named.isEmpty()) return leave()
        room = named
        val client = RoomClient({ open.core.call(it) }, open.scope)
        client.showsOnly(TAB, others = open.rooms::hear)
        client.shellEffectPerformer = { perform(open, it) }
        rooms = client
        client.open(named, tab = TAB, root = true)
    }

    private suspend fun asked(open: AppSession.Open): LockerFillRequest? {
        passkeys?.let { return it.request(open) }
        intent.getByteArrayExtra(EXTRA_ASK)?.let { return LockerFillRequest(fill = LockerFillAsk.ADAPTER.decode(it)) }
        return LoginToKeep.take(intent.getIntExtra(EXTRA_KEEP, 0))
    }

    private suspend fun perform(open: AppSession.Open, effect: ShellEffect): ShellEffectResult = when {
        effect.owner_check != null -> withContext(Dispatchers.Main) { checkOwner(this@FillActivity, effect.owner_check!!) }
        effect.fill_answer != null -> withContext(Dispatchers.Main) {
            give(effect.fill_answer!!)
            ShellEffectResult(done = ShellDone())
        }
        effect.open_settings != null -> open.effects.performShell(effect)
        else -> ShellEffectResult(failed = ShellFailed(reason = EffectReason.UNAVAILABLE))
    }.copy(effect_id = effect.effect_id)

    private fun give(answer: ShellFillAnswer) {
        if (answered) return
        answered = true
        val page = passkeys
        val login = answer.login
        if (page != null) {
            page.answer(answer)?.let { setResult(RESULT_OK, it) }
        } else if (login != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Suggestions.filled(this, boxes(), login)?.let {
                setResult(RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, it))
            }
        }
        finish()
    }

    private fun boxes(): List<FillBox> {
        val kinds = intent.getIntArrayExtra(EXTRA_KINDS) ?: IntArray(0)
        return IntentCompat.getParcelableArrayListExtra(intent, EXTRA_BOXES, AutofillId::class.java).orEmpty()
            .zip(kinds.toTypedArray()) { id, kind -> LockerFillBox.fromValue(kind)?.let { FillBox(id, it) } }
            .filterNotNull()
    }

    /** Whatever takes the page off the screen ends the ask, but the phone's own passcode page. */
    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations && OwnerPrompt.passcode == null) leave()
    }

    private fun leave() {
        rooms?.coverSecureRoomsImmediately()
        if (!answered) {
            answered = true
            val ended = LockerFillRequest(end = LockerFillEnd(room = room))
            session?.let { open -> open.scope.launch { open.askLocker(ended) } }
        }
        finish()
    }

    override fun onResume() {
        super.onResume()
        OwnerPrompt.resumed.value = true
    }

    override fun onPause() {
        OwnerPrompt.resumed.value = false
        super.onPause()
    }

    override fun onDestroy() {
        rooms = null
        if (session != null) AppSession.release()
        super.onDestroy()
    }

    internal companion object {
        private const val TAB = "fill"
        private const val EXTRA_ASK = "org.centraid.android.autofill.ASK"
        private const val EXTRA_BOXES = "org.centraid.android.autofill.BOXES"
        private const val EXTRA_KINDS = "org.centraid.android.autofill.KINDS"
        private const val EXTRA_KEEP = "org.centraid.android.autofill.KEEP"

        private fun page(context: Context) = Intent(context, FillActivity::class.java)

        /** The request code tells the system one ask from another; the last of each kind stands. */
        @RequiresApi(Build.VERSION_CODES.O)
        fun toFill(context: Context, ask: LockerFillAsk, boxes: List<FillBox>): IntentSender {
            val open = page(context).putExtra(EXTRA_ASK, ask.encode())
                .putParcelableArrayListExtra(EXTRA_BOXES, ArrayList(boxes.map { it.id }))
                .putExtra(EXTRA_KINDS, boxes.map { it.kind.value }.toIntArray())
            return PendingIntent.getActivity(
                context, if (ask.all) 2 else 1, open, PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            ).intentSender
        }

        fun toKeep(context: Context, login: LockerFillRequest): PendingIntent = PendingIntent.getActivity(
            context,
            3,
            page(context).putExtra(EXTRA_KEEP, LoginToKeep.hold(login)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        /** Android writes what was asked into the page's intent, so this one alone may be changed. */
        @RequiresApi(PasskeyPage.FIRST_SDK)
        fun forPasskeys(context: Context, code: Int): PendingIntent = PendingIntent.getActivity(
            context,
            code,
            page(context).putExtra(PasskeyPage.EXTRA, true),
            PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_MUTABLE,
        )
    }
}
