package app.tgdisco

import android.app.Activity
import android.content.pm.ActivityInfo
import android.graphics.Color
import androidx.core.graphics.drawable.toDrawable
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/** Полосы системы сверху и снизу продолжают тему страницы. Зовёт Rust. */
object Look {
    private var light = false
    private var color: Int? = null
    private var full = false

    internal fun start() = nativeInit()

    @JvmStatic
    fun set(light: Boolean, color: Int) {
        mainThread.post {
            this.light = light
            this.color = color
            MainActivity.current?.get()?.let(::apply)
        }
    }

    /** Видео на весь экран: полосы системы прячутся, а широкий кадр поворачивает телефон набок. */
    @JvmStatic
    fun fullscreen(on: Boolean, wide: Boolean) {
        mainThread.post {
            full = on
            val activity = MainActivity.current?.get() ?: return@post
            val window = activity.window
            val bars = WindowInsetsCompat.Type.systemBars()
            WindowCompat.getInsetsController(window, window.decorView).run {
                systemBarsBehavior =
                    WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                if (on) hide(bars) else show(bars)
            }
            activity.requestedOrientation = when {
                on && wide -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                else -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            }
            apply(activity)
        }
    }

    internal fun apply(activity: Activity) {
        val window = activity.window
        // Возле выреза камеры видно само окно: рядом с видео оно должно быть чёрным.
        (if (full) Color.BLACK else color)?.let { window.setBackgroundDrawable(it.toDrawable()) }
        WindowCompat.getInsetsController(window, window.decorView).run {
            isAppearanceLightStatusBars = light
            isAppearanceLightNavigationBars = light
        }
    }

    @JvmStatic
    private external fun nativeInit()
}
