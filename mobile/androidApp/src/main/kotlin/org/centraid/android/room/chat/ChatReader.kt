package org.centraid.android.room.chat

import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import centraid.core.v1.RoomChatMessage
import java.util.Locale

/** Reads an answer aloud with the phone's own offline voice; never a networked one. */
internal class ChatReader {
    private var engine: TextToSpeech? = null
    private var serial = 0L
    private var completion: ((Boolean) -> Unit)? = null
    var key by mutableStateOf<String?>(null)
        private set
    var ready by mutableStateOf(false)
        private set

    fun start(context: android.content.Context) {
        val main = android.os.Handler(android.os.Looper.getMainLooper())
        engine = TextToSpeech(context.applicationContext) { status ->
            main.post {
                val tts = engine ?: return@post
                if (status != TextToSpeech.SUCCESS) return@post
                val voice = tts.voices?.firstOrNull {
                    it.locale.language == Locale.getDefault().language &&
                        !it.isNetworkConnectionRequired && TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED !in it.features.orEmpty()
                } ?: return@post
                if (tts.setVoice(voice) != TextToSpeech.SUCCESS) return@post
                tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                    override fun onStart(id: String?) = Unit
                    override fun onDone(id: String?) {
                        main.post { finish(id, true) }
                    }
                    override fun onStop(id: String?, interrupted: Boolean) {
                        main.post { finish(id, false) }
                    }
                    @Deprecated("Legacy callback")
                    override fun onError(id: String?) { main.post { finish(id, false) } }
                })
                ready = true
            }
        }
    }

    private fun finish(id: String?, ok: Boolean) {
        if (id != serial.toString()) return
        key = null
        val callback = completion
        completion = null
        callback?.invoke(ok)
    }

    fun toggle(message: RoomChatMessage, done: ((Boolean) -> Unit)? = null) {
        val same = key == message.key
        stop()
        if (!same && ready && engine?.speak(message.text, TextToSpeech.QUEUE_FLUSH, null, serial.toString()) == TextToSpeech.SUCCESS) {
            key = message.key
            completion = done
        } else done?.invoke(false)
    }

    fun stop() {
        val callback = completion
        completion = null
        callback?.invoke(false)
        serial++
        key = null
        engine?.stop()
    }

    fun close() {
        stop()
        ready = false
        engine?.shutdown()
        engine = null
    }
}
