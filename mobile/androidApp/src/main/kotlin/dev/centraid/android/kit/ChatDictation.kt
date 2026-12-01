package dev.centraid.android.kit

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
        get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && SpeechRecognizer.isOnDeviceRecognitionAvailable(context)

    fun start(onText: (String) -> Unit) {
        if (listening || Build.VERSION.SDK_INT < Build.VERSION_CODES.S || !available) return
        val created = SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
        created.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) = Unit
            override fun onBeginningOfSpeech() = Unit
            override fun onRmsChanged(rmsdB: Float) {
                level = ((rmsdB + 2f) / 12f).coerceIn(0f, 1f)
            }
            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEndOfSpeech() = Unit
            override fun onError(error: Int) = stop()
            override fun onResults(results: Bundle?) {
                words(results)?.let { transcript = it; onText(it) }
                stop()
            }
            override fun onPartialResults(partialResults: Bundle?) {
                words(partialResults)?.let { transcript = it; onText(it) }
            }
            override fun onEvent(eventType: Int, params: Bundle?) = Unit
        })
        recognizer = created
        transcript = ""
        listening = true
        created.startListening(
            Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true),
        )
    }

    fun stop() {
        recognizer?.stopListening()
        recognizer?.destroy()
        recognizer = null
        listening = false
        level = 0f
    }

    private fun words(bundle: Bundle?): String? =
        bundle?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.takeIf { it.isNotBlank() }
}
