package app.tgdisco

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.util.DisplayMetrics
import android.util.Log
import android.util.Size
import android.view.Display
import android.view.Surface
import java.nio.ByteBuffer
import org.webrtc.EglBase
import org.webrtc.SurfaceTextureHelper
import org.webrtc.VideoFrame

/**
 * Показ экрана. Своя реализация вместо встроенной в NTgCalls: она следует за поворотом
 * телефона, замечает остановку из шторки и отдаёт [projection] для записи звука приложений.
 *
 * Разрешение на Android 14+ одноразовое, поэтому сеанс живёт ровно один показ.
 */
internal object ScreenShare {
    private const val TAG = "TgDisco.Screen"

    /** Неподвижный экран не даёт новых кадров, а новому зрителю картинка нужна сразу. */
    private const val REPEAT_MS = 500L
    private const val PREVIEW_MS = 100L

    private class Limits(val long: Int, val short: Int, val fps: Int)

    private class Session(
        val chat: Long,
        val egl: EglBase,
        val helper: SurfaceTextureHelper,
        val surface: Surface,
        val display: VirtualDisplay,
    )

    @Volatile
    var projection: MediaProjection? = null
        private set
    private var session: Session? = null
    private var limits = Limits(1280, 720, 30)

    /** Показывают одно приложение, и сейчас оно свёрнуто: система отдаёт вместо него черноту. */
    @Volatile
    private var hidden = false
    private var density = DisplayMetrics.DENSITY_DEFAULT
    private lateinit var displays: DisplayManager

    // Поля ниже трогает только поток захвата.
    private var picture = ByteArray(0)
    private var pictureSize = Size(0, 0)
    private var nextFrameNs = 0L
    private var nextPreviewMs = 0L
    private var repeat: Runnable? = null

    private val ending = object : MediaProjection.Callback() {
        override fun onStop() {
            val chat = synchronized(this@ScreenShare) { session?.chat }
            stop()
            // Остановили из шторки или погасили экран: звонок должен об этом узнать.
            chat?.let(CallBridge::screenEnded)
        }

        override fun onCapturedContentResize(width: Int, height: Int) = resize(Size(width, height))

        override fun onCapturedContentVisibilityChanged(isVisible: Boolean) {
            hidden = !isVisible
        }
    }

    private val rotation = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(id: Int) = Unit
        override fun onDisplayRemoved(id: Int) = Unit
        override fun onDisplayChanged(id: Int) {
            // Начиная с Android 14 размер сообщает сам сеанс: показывать могут и одно окно.
            if (id == Display.DEFAULT_DISPLAY && Build.VERSION.SDK_INT < 34) resize(screenSize())
        }
    }

    @Synchronized
    fun grant(context: Context, consent: Intent) {
        stop()
        val manager = context.getSystemService(MediaProjectionManager::class.java)
        val granted = checkNotNull(manager.getMediaProjection(Activity.RESULT_OK, consent)) {
            "система не отдала запись экрана"
        }
        hidden = false
        granted.registerCallback(ending, mainThread)
        projection = granted
    }

    /** Возвращает размер, в котором пойдёт картинка. */
    @Synchronized
    fun configure(context: Context, width: Int, height: Int, fps: Int): Size {
        displays = context.getSystemService(DisplayManager::class.java)
        density = context.resources.displayMetrics.densityDpi
        limits = Limits(maxOf(width, height), minOf(width, height), fps)
        return fit(screenSize())
    }

    @Synchronized
    fun start(chat: Long) {
        // Камеру могли включить посреди показа — он продолжается как был.
        if (session != null) return
        val projection = checkNotNull(projection) { "показ экрана не разрешён" }
        val size = fit(screenSize())
        val egl = EglBase.create(null, EglBase.CONFIG_PIXEL_BUFFER)
        val helper = SurfaceTextureHelper.create("screen-capture", egl.eglBaseContext)
        helper.setTextureSize(size.width, size.height)
        val surface = Surface(helper.surfaceTexture)
        val display = projection.createVirtualDisplay(
            "TgDisco", size.width, size.height, density,
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, surface, null, mainThread,
        )
        if (display == null) {
            surface.release()
            helper.dispose()
            egl.release()
            error("система не дала снимать экран")
        }
        val started = Session(chat, egl, helper, surface, display)
        session = started
        helper.startListening { frame -> accept(chat, helper.handler, frame) }
        displays.registerDisplayListener(rotation, mainThread)
    }

    @Synchronized
    fun stop() {
        session?.run {
            session = null
            displays.unregisterDisplayListener(rotation)
            helper.stopListening()
            display.release()
            surface.release()
            helper.dispose()
            egl.release()
        }
        projection?.run {
            projection = null
            unregisterCallback(ending)
            stop()
            CallService.projectionEnded()
        }
    }

    @Synchronized
    private fun resize(content: Size) {
        val session = session ?: return
        val size = fit(content)
        session.helper.setTextureSize(size.width, size.height)
        session.display.resize(size.width, size.height, density)
    }

    private fun screenSize(): Size {
        val metrics = DisplayMetrics()
        @Suppress("DEPRECATION")
        displays.getDisplay(Display.DEFAULT_DISPLAY).getRealMetrics(metrics)
        return Size(metrics.widthPixels, metrics.heightPixels)
    }

    /** Вписывает экран в качество стрима, сохраняя пропорции; стороны обязаны быть чётными. */
    private fun fit(content: Size): Size {
        val (long, short) = maxOf(content.width, content.height) to
            minOf(content.width, content.height)
        val scale = minOf(1.0, limits.long / long.toDouble(), limits.short / short.toDouble())
        fun side(length: Int) = maxOf(2, (length * scale).toInt() and 1.inv())
        return Size(side(content.width), side(content.height))
    }

    private fun accept(chat: Long, handler: Handler, frame: VideoFrame) {
        // Зрители продолжают видеть последнюю картинку.
        if (hidden) return
        // Экран может обновляться 120 раз в секунду; лишнее отбрасываем до копирования.
        val interval = 1_000_000_000L / limits.fps
        if (frame.timestampNs < nextFrameNs - interval / 4) return
        nextFrameNs = maxOf(nextFrameNs + interval, frame.timestampNs + interval / 2)

        val buffer = frame.buffer.toI420() ?: return
        try {
            pack(buffer)
        } finally {
            buffer.release()
        }
        send(chat, handler)
    }

    private fun send(chat: Long, handler: Handler) {
        CallBridge.sendScreen(chat, pictureSize.width, pictureSize.height, picture)
        val now = System.currentTimeMillis()
        if (now >= nextPreviewMs) {
            nextPreviewMs = now + PREVIEW_MS
            CallBridge.previewScreen(pictureSize.width, pictureSize.height, picture)
        }
        repeat?.let(handler::removeCallbacks)
        repeat = Runnable { send(chat, handler) }.also { handler.postDelayed(it, REPEAT_MS) }
    }

    private fun pack(buffer: VideoFrame.I420Buffer) {
        val (width, height) = buffer.width to buffer.height
        val (halfWidth, halfHeight) = (width + 1) / 2 to (height + 1) / 2
        val length = width * height + 2 * halfWidth * halfHeight
        if (picture.size != length) picture = ByteArray(length)
        pictureSize = Size(width, height)
        var offset = copy(buffer.dataY, buffer.strideY, width, height, 0)
        offset = copy(buffer.dataU, buffer.strideU, halfWidth, halfHeight, offset)
        copy(buffer.dataV, buffer.strideV, halfWidth, halfHeight, offset)
    }

    private fun copy(plane: ByteBuffer, stride: Int, width: Int, height: Int, start: Int): Int {
        val source = plane.duplicate()
        if (stride == width) {
            source.get(picture, start, width * height)
        } else {
            for (row in 0 until height) {
                source.position(row * stride)
                source.get(picture, start + row * width, width)
            }
        }
        return start + width * height
    }
}
