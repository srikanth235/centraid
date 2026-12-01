package dev.centraid.android.kit

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.net.Uri
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class ChatImageOcrTest {
    @Test
    fun preparedPhotoCarriesReadablePixelsAndRecognizedTextAfterPickerFileIsReleased() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val photo = Bitmap.createBitmap(1000, 340, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(photo)
        canvas.drawColor(Color.WHITE)
        val ink = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK; textSize = 65f }
        canvas.drawText("ORCHARD RECEIPT", 30f, 125f, ink)
        canvas.drawText("TOTAL 25.00", 30f, 230f, ink)
        val file = File.createTempFile("receipt", ".png", context.cacheDir)
        try {
            file.outputStream().use { assertTrue(photo.compress(Bitmap.CompressFormat.PNG, 100, it)) }
            val item = requireNotNull(AndroidOcrExtractor.prepare(context, Uri.fromFile(file), "receipt.png"))
            assertTrue(file.delete())
            assertTrue(item.path.isEmpty())
            val bytes = item.chat_image.toByteArray()
            val image = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
            assertEquals(448, maxOf(image.width, image.height))
            assertEquals("image/jpeg", item.media_type)
            assertTrue(item.ocr_lines.toString(), item.ocr_lines.joinToString(" ").contains("25.00"))
        } finally {
            file.delete()
            photo.recycle()
        }
    }
}
