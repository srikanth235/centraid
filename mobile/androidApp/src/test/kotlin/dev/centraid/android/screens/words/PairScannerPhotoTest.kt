package dev.centraid.android.screens.words

import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import androidx.test.core.app.ApplicationProvider
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@org.robolectric.annotation.GraphicsMode(org.robolectric.annotation.GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class PairScannerPhotoTest {
    @get:Rule val folder = TemporaryFolder()

    private val pairLine = """{"v":1,"gw":"a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1","relay":"https://use1-1.relay.n0.iroh-canary.iroh.link/","addrs":["192.168.100.200:8443","10.200.100.250:8443","[fd00:1234:5678::abcd]:8443","adas-macbook-pro.local:8443"],"secret":"c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3","exp_ms":1790000000000,"label":"adas-macbook-pro"}"""

    private fun render(module: Int, format: Bitmap.CompressFormat, name: String, inverted: Boolean = false): Uri {
        val matrix = QRCodeWriter().encode(
            pairLine,
            BarcodeFormat.QR_CODE,
            0,
            0,
            mapOf(EncodeHintType.MARGIN to 4),
        )
        val bitmap = Bitmap.createBitmap(matrix.width * module, matrix.height * module, Bitmap.Config.ARGB_8888)
        for (x in 0 until bitmap.width) for (y in 0 until bitmap.height) {
            bitmap.setPixel(x, y, if (matrix[x / module, y / module] != inverted) Color.BLACK else Color.WHITE)
        }
        val file = File(folder.root, name)
        file.outputStream().use { bitmap.compress(format, 95, it) }
        return Uri.fromFile(file)
    }

    @Test
    fun aChosenPngOfTheSquareIsRead() {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        assertEquals(pairLine, readSquare(context, render(8, Bitmap.CompressFormat.PNG, "a.png")))
        assertEquals(pairLine, readSquare(context, render(6, Bitmap.CompressFormat.PNG, "b.png")))
    }

    @Test
    fun aChosenJpegOfTheSquareIsRead() {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        assertEquals(pairLine, readSquare(context, render(8, Bitmap.CompressFormat.JPEG, "c.jpg")))
    }

    @Test
    fun aTerminalScreenshotOfLightModulesOnDarkIsRead() {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        assertEquals(pairLine, readSquare(context, render(8, Bitmap.CompressFormat.PNG, "d.png", inverted = true)))
    }
}
