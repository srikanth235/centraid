@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Matrix
import android.opengl.GLES20
import androidx.media3.common.VideoFrameProcessingException
import androidx.media3.common.util.GlProgram
import androidx.media3.common.util.GlUtil
import androidx.media3.common.util.Size
import androidx.media3.effect.BaseGlShaderProgram
import androidx.media3.effect.GlEffect
import androidx.media3.effect.MatrixTransformation

/** Places a video's upright frames in the finished frame, by the photo's own steps. */
internal class FilmPlacement(private val plan: PhotoEditPlan, private val finished: PhotoSize) : MatrixTransformation {
    private var placed = Matrix()

    override fun configure(inputWidth: Int, inputHeight: Int): Size {
        val upright = PhotoSize(inputWidth, inputHeight)
        placed = Matrix().apply {
            setScale(inputWidth / 2f, -inputHeight / 2f)
            postTranslate(inputWidth / 2f, inputHeight / 2f)
            postConcat(plan.placement(upright, finished))
            postTranslate(-finished.width / 2f, -finished.height / 2f)
            postScale(2f / finished.width, -2f / finished.height)
        }
        return Size(finished.width, finished.height)
    }

    override fun getMatrix(presentationTimeUs: Long): Matrix = placed

    override fun isNoOp(inputWidth: Int, inputHeight: Int): Boolean = false
}

/** The photo's own colour steps on each frame. [colours] can change while the video plays. */
internal class FilmColours(@Volatile var colours: PhotoColours) : GlEffect {
    override fun toGlShaderProgram(context: Context, useHdr: Boolean) = FilmColoursProgram(this)

    override fun isNoOp(inputWidth: Int, inputHeight: Int): Boolean = false
}

private const val VERTEX = """
attribute vec4 aFramePosition;
varying vec2 vAt;
void main() {
  gl_Position = aFramePosition;
  vAt = aFramePosition.xy * 0.5 + 0.5;
}
"""

/** `PhotoColours.colour` in whole numbers: the curve, then the matrix in 4096ths, rounded and held to a byte. */
private const val FRAGMENT = """
precision highp float;
varying vec2 vAt;
uniform sampler2D uFrame;
uniform sampler2D uCurve;
uniform mat3 uMatrix;
uniform vec3 uAdded;
float curved(float level) {
  float at = floor(level * 255.0 + 0.5);
  return floor(texture2D(uCurve, vec2((at + 0.5) / 256.0, 0.5)).r * 255.0 + 0.5);
}
void main() {
  vec3 frame = texture2D(uFrame, vAt).rgb;
  vec3 level = vec3(curved(frame.r), curved(frame.g), curved(frame.b));
  vec3 made = floor((uMatrix * level + uAdded) / 4096.0);
  gl_FragColor = vec4(clamp(made / 255.0, 0.0, 1.0), 1.0);
}
"""

internal class FilmColoursProgram(private val effect: FilmColours) : BaseGlShaderProgram(false, 1) {
    private val program: GlProgram
    private var curve = 0
    private var drawn: PhotoColours? = null

    init {
        try {
            program = GlProgram(VERTEX, FRAGMENT)
            program.setBufferAttribute(
                "aFramePosition", GlUtil.getNormalizedCoordinateBounds(), GlUtil.HOMOGENEOUS_COORDINATE_VECTOR_SIZE,
            )
        } catch (failure: GlUtil.GlException) {
            throw VideoFrameProcessingException(failure)
        }
    }

    override fun configure(inputWidth: Int, inputHeight: Int) = Size(inputWidth, inputHeight)

    override fun drawFrame(inputTexId: Int, presentationTimeUs: Long) {
        try {
            program.use()
            val now = effect.colours
            if (now !== drawn) {
                val levels = curveOf(now)
                if (curve == 0) curve = GlUtil.createTexture(levels) else GlUtil.setTexture(curve, levels)
                levels.recycle()
                program.setFloatsUniform("uMatrix", now.columns)
                program.setFloatsUniform("uAdded", now.addedAfter)
                drawn = now
            }
            program.setSamplerTexIdUniform("uFrame", inputTexId, 0)
            program.setSamplerTexIdUniform("uCurve", curve, 1)
            program.bindAttributesAndUniforms()
            GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)
        } catch (failure: GlUtil.GlException) {
            throw VideoFrameProcessingException(failure, presentationTimeUs)
        }
    }

    override fun release() {
        super.release()
        try {
            program.delete()
            if (curve != 0) GlUtil.deleteTexture(curve)
        } catch (failure: GlUtil.GlException) {
            throw VideoFrameProcessingException(failure)
        }
    }

    private fun curveOf(colours: PhotoColours): Bitmap {
        val levels = IntArray(256) { Color.rgb(colours.curve[it], colours.curve[it], colours.curve[it]) }
        return Bitmap.createBitmap(levels, 256, 1, Bitmap.Config.ARGB_8888)
    }
}
