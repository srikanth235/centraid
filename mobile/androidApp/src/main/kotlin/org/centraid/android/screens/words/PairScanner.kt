package org.centraid.android.screens.words

import org.centraid.android.kit.KitWords
import org.centraid.android.kit.effectAttempt
import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.setValue
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import centraid.core.v1.ShellScanCode
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import org.centraid.android.kit.KitTonalButton
import org.centraid.android.kit.KitType
import org.centraid.android.kit.kitTextStyle

/**
 * THE SQUARE, READ BY THE CAMERA (#1047 E6) — the Android twin of iOS
 * `PairScanner`. A CameraX preview and an `ImageAnalysis` that hands each
 * frame's luminance plane to ZXing's QR reader, answering the first code it
 * reads once: a scan is a deliberate act and pairs at once (`Scanned`).
 *
 * ZXING, NOT ML KIT OR THE PLAY SERVICES SCANNER: the reader is a small pure-
 * Java Apache-2.0 library that runs on a phone with no Play Services, ships no
 * model and downloads nothing; `ALSO_INVERTED` reads the laptop's square when a
 * dark terminal draws it light-on-dark.
 *
 * The CAMERA grant is [CodeScanDoor]'s to ask for, at the moment the member
 * tapped Scan and never before; this dialog is drawn only once it is held.
 * [onPhoto] closes it for the photo picker; [onCancel] closes it; the paste
 * field is still there.
 */
@Composable
internal fun PairScanner(
    photoLabel: String,
    onRead: (String) -> Unit,
    onPhoto: () -> Unit,
    onCancel: () -> Unit,
) {
    Dialog(
        onDismissRequest = onCancel,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize().background(Color.Black).testTag("pair-scanner")) {
            CameraPreview(onRead)
            Viewfinder()
            Column(
                Modifier
                    .align(Alignment.BottomCenter)
                    .safeDrawingPadding()
                    .padding(horizontal = 16.dp, vertical = 16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                // A SCREENSHOT OF THE SQUARE, from the camera screen.
                if (photoLabel.isNotEmpty()) {
                    KitTonalButton(
                        label = photoLabel,
                        testTag = "pair-scan-photo",
                        modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
                        onPress = onPhoto,
                    )
                }
                Box(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp)
                        .clip(CircleShape)
                        .background(Color.White)
                        .clickable(onClick = onCancel)
                        .testTag("pair-scan-close")
                        .semantics { role = Role.Button },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(KitWords.CANCEL, style = kitTextStyle(KitType.Key), color = Color.Black)
                }
            }
        }
    }
}

/** THE SQUARE TO AIM AT (PairDeviceScan): the camera dimmed outside a round-cornered square, drawn once in the middle. */
@Composable
private fun Viewfinder() {
    Canvas(
        Modifier
            .fillMaxSize()
            .graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen)
            .clearAndSetSemantics { },
    ) {
        val side = 240.dp.toPx()
        val corner = CornerRadius(24.dp.toPx())
        val topLeft = Offset((size.width - side) / 2f, size.height * 0.44f - side / 2f)
        val frame = Size(side, side)
        drawRect(Color.Black.copy(alpha = 0.6f))
        drawRoundRect(Color.Black, topLeft, frame, corner, blendMode = BlendMode.Clear)
        drawRoundRect(Color.White.copy(alpha = 0.9f), topLeft, frame, corner, style = Stroke(3.dp.toPx()))
    }
}

@Composable
internal fun CameraPreview(onRead: (String) -> Unit, light: Boolean = false, onHasLight: (Boolean) -> Unit = {}) {
    val hasLight by rememberUpdatedState(onHasLight)
    var bound by remember { mutableStateOf<Camera?>(null) }
    LaunchedEffect(bound, light) { bound?.cameraControl?.enableTorch(light) }
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val read by rememberUpdatedState(onRead)
    val view = remember { PreviewView(context) }
    DisposableEffect(owner) {
        val answered = AtomicBoolean(false)
        val main = Handler(Looper.getMainLooper())
        val worker = Executors.newSingleThreadExecutor()
        val reader = MultiFormatReader().apply {
            setHints(
                mapOf(
                    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                    DecodeHintType.TRY_HARDER to true,
                    DecodeHintType.ALSO_INVERTED to true,
                ),
            )
        }
        val preview = Preview.Builder().build().also { it.setSurfaceProvider(view.surfaceProvider) }
        val analysis = ImageAnalysis.Builder()
            .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
            .build()
        analysis.setAnalyzer(worker) { image ->
            val code = try {
                if (answered.get()) null else decode(reader, image)
            } finally {
                image.close()
            }
            if (code != null) main.post {
                if (answered.compareAndSet(false, true)) read(code)
            }
        }
        var provider: ProcessCameraProvider? = null
        val future = ProcessCameraProvider.getInstance(context)
        future.addListener(
            {
                if (answered.get()) return@addListener
                val cameras = runCatching { future.get() }.getOrNull() ?: return@addListener
                provider = cameras
                val selector = when {
                    runCatching { cameras.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA) }.getOrDefault(false) ->
                        CameraSelector.DEFAULT_BACK_CAMERA
                    else -> CameraSelector.DEFAULT_FRONT_CAMERA
                }
                runCatching {
                    cameras.unbindAll()
                    cameras.bindToLifecycle(owner, selector, preview, analysis)
                }.onSuccess {
                    bound = it
                    hasLight(it.cameraInfo.hasFlashUnit())
                }
            },
            ContextCompat.getMainExecutor(context),
        )
        onDispose {
            answered.set(true)
            runCatching { provider?.unbind(preview, analysis) }
            analysis.clearAnalyzer()
            worker.shutdown()
        }
    }
    AndroidView(factory = { view }, modifier = Modifier.fillMaxSize())
}

/** One frame's Y plane, as ZXing reads it; null when it holds no QR code. */
private fun decode(reader: MultiFormatReader, image: ImageProxy): String? {
    val plane = image.planes.firstOrNull() ?: return null
    val buffer = plane.buffer.duplicate().apply { rewind() }
    val bytes = ByteArray(buffer.remaining()).also { buffer.get(it) }
    val stride = plane.rowStride
    if (bytes.size < stride * (image.height - 1) + image.width) return null
    val source = PlanarYUVLuminanceSource(bytes, stride, image.height, 0, 0, image.width, image.height, false)
    return try {
        reader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text
    } catch (_: ReaderException) {
        null
    } finally {
        reader.reset()
    }
}

/**
 * THE SQUARE, READ OUT OF A PHOTO — the camera-less scan (`PhotoTapped`). The
 * system photo picker hands back one image the member chose (no storage grant:
 * the picker is the grant), and the same ZXing reader decodes it. Null when the
 * image holds no QR code, or will not decode. Large photos are sampled down to
 * about 2048 px on the long side first: a QR read needs the module grid, not
 * every pixel, and a full-size bitmap is tens of megabytes. Call off the main
 * thread.
 */
internal fun readSquare(context: Context, uri: Uri): String? {
    val resolver = context.contentResolver
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= 2048) sample *= 2
    val options = BitmapFactory.Options().apply { inSampleSize = sample }
    val bitmap = resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) } ?: return null
    val pixels = IntArray(bitmap.width * bitmap.height)
    bitmap.getPixels(pixels, 0, bitmap.width, 0, 0, bitmap.width, bitmap.height)
    val source = RGBLuminanceSource(bitmap.width, bitmap.height, pixels)
    bitmap.recycle()
    val reader = MultiFormatReader().apply {
        setHints(
            mapOf(
                DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                DecodeHintType.TRY_HARDER to true,
                DecodeHintType.ALSO_INVERTED to true,
            ),
        )
    }
    return try {
        reader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text
    } catch (_: ReaderException) {
        null
    }
}

/** How a scan ended. [Read] is empty for a picture that holds no square. */
internal sealed interface CodeScan {
    class Read(val text: String) : CodeScan
    data object TypeInstead : CodeScan
    data object Closed : CodeScan
    data object Refused : CodeScan
}

/**
 * THE PERFORMER OF `ScanCode` (#1135): read one QR code. With a camera, the
 * scanner above (its "choose a photo" control labelled by Rust); with none, the
 * system photo picker (no grant to ask for: the picker hands back only the one
 * image chosen). The CAMERA grant is asked for here, at the moment Rust asked
 * for a scan, never before. A code read is its text; a photo that holds no
 * square is the empty string (an outcome, not a failure); backing out and a
 * refused grant are null. This decides nothing and writes no copy.
 *
 * [Host] is composed once beside the effect performer; [scan] suspends until
 * the member answers.
 */
internal class CodeScanDoor {
    private class Ask(val photoLabel: String, val setup: ShellScanCode? = null) {
        val answer = CompletableDeferred<CodeScan>()
        var launched = false
        var scanning by mutableStateOf(false)
        var picked by mutableStateOf<Uri?>(null)
    }

    private var ask by mutableStateOf<Ask?>(null)

    suspend fun scan(photoLabel: String): String? = (answered(Ask(photoLabel)) as? CodeScan.Read)?.text

    suspend fun scanSetupCode(words: ShellScanCode): CodeScan = answered(Ask(words.picture_label, words))

    private suspend fun answered(next: Ask): CodeScan {
        ask?.answer?.complete(CodeScan.Closed)
        ask = next
        return try {
            next.answer.await()
        } finally {
            if (ask === next) ask = null
        }
    }

    @Composable
    fun Host() {
        val current = ask ?: return
        key(current) { Scan(current) }
    }

    @Composable
    private fun Scan(current: Ask) {
        val context = LocalContext.current
        val grant = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            if (granted) current.scanning = true else current.answer.complete(CodeScan.Refused)
        }
        val photo = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
            if (uri != null) current.picked = uri else if (!current.scanning) current.answer.complete(CodeScan.Closed)
        }
        val hasCamera = context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
        val pickPhoto = { photo.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
        LaunchedEffect(current.picked) {
            val uri = current.picked
            if (uri != null) {
                val code = withContext(Dispatchers.IO) { effectAttempt { readSquare(context, uri) }.getOrNull() }
                current.answer.complete(CodeScan.Read(code.orEmpty()))
            } else if (!current.launched) {
                // A recreated host reconnects to an outstanding launcher without opening it twice.
                current.launched = true
                when {
                    !hasCamera -> if (current.setup == null) pickPhoto() else current.scanning = true
                    ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED ->
                        current.scanning = true
                    else -> grant.launch(Manifest.permission.CAMERA)
                }
            }
        }
        if (current.scanning && current.setup != null) {
            SetupCodeScanner(
                words = current.setup,
                camera = hasCamera,
                onRead = { current.answer.complete(CodeScan.Read(it)) },
                onPicture = pickPhoto,
                onType = { current.answer.complete(CodeScan.TypeInstead) },
                onClose = { current.answer.complete(CodeScan.Closed) },
            )
        } else if (current.scanning) {
            PairScanner(
                photoLabel = current.photoLabel,
                onRead = { current.answer.complete(CodeScan.Read(it)) },
                onPhoto = {
                    current.scanning = false
                    pickPhoto()
                },
                onCancel = { current.answer.complete(CodeScan.Closed) },
            )
        }
    }
}
