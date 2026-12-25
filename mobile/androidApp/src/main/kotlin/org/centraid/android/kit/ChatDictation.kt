package org.centraid.android.kit

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/**
 * Chat's dictation (`ChatDictation`): the phone's own speech recognition, into the draft. Only the
 * on-device recogniser is used, never the networked one: a question about the vault never leaves the
 * phone, so a phone without it does not offer dictation.
 */
internal class ChatDictation(private val context: Context) {
    var listening by mutableStateOf(false)
        private set
    var transcript by mutableStateOf("")
        private set
    var level by mutableFloatStateOf(0f)
        private set

    private var recognizer: SpeechRecognizer? = null

    val available: Boolean
        get() = offersMic(Build.VERSION.SDK_INT) { SpeechRecognizer.isOnDeviceRecognitionAvailable(context) }

    companion object {
        /** The mic is offered only where the on-device recogniser is guaranteed, never the networked one. */
        internal fun offersMic(sdk: Int, onDeviceRecogniser: () -> Boolean): Boolean =
            sdk >= Build.VERSION_CODES.S && onDeviceRecogniser()
    }

    fun start(onText: (String) -> Unit, onFinal: ((String?) -> Unit)? = null) {
        if (listening || Build.VERSION.SDK_INT < Build.VERSION_CODES.S || !available) {
            onFinal?.invoke(null)
            return
        }
        val created = runCatching { SpeechRecognizer.createOnDeviceSpeechRecognizer(context) }.getOrNull()
        if (created == null) {
            onFinal?.invoke(null)
            return
        }
        created.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) = Unit
            override fun onBeginningOfSpeech() = Unit
            override fun onRmsChanged(rmsdB: Float) {
                if (recognizer !== created) return
                level = ((rmsdB + 2f) / 12f).coerceIn(0f, 1f)
            }
            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEndOfSpeech() = Unit
            override fun onError(error: Int) {
                if (recognizer !== created) return
                stop()
                onFinal?.invoke(null)
            }
            override fun onResults(results: Bundle?) {
                if (recognizer !== created) return
                val result = words(results)
                result?.let { transcript = it; onText(it) }
                stop()
                onFinal?.invoke(result)
            }
            override fun onPartialResults(partialResults: Bundle?) {
                if (recognizer !== created) return
                words(partialResults)?.let { transcript = it; onText(it) }
            }
            override fun onEvent(eventType: Int, params: Bundle?) = Unit
        })
        recognizer = created
        transcript = ""
        listening = true
        runCatching { created.startListening(
            Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true),
        ) }.onFailure {
            stop()
            onFinal?.invoke(null)
        }
    }

    fun stop() {
        val previous = recognizer
        recognizer = null
        previous?.cancel()
        previous?.destroy()
        listening = false
        level = 0f
    }

    private fun words(bundle: Bundle?): String? =
        bundle?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.takeIf { it.isNotBlank() }
}
