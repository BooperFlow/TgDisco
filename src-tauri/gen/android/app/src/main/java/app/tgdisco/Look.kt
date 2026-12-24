package app.tgdisco

import android.app.Activity
import androidx.core.graphics.drawable.toDrawable
import androidx.core.view.WindowCompat

/** Полосы системы сверху и снизу продолжают тему страницы. Зовёт Rust. */
object Look {
    private var light = false
    private var color: Int? = null

    internal fun start() = nativeInit()

    @JvmStatic
    fun set(light: Boolean, color: Int) {
        mainThread.post {
            this.light = light
            this.color = color
            MainActivity.current?.get()?.let(::apply)
        }
    }

    internal fun apply(activity: Activity) {
        val window = activity.window
        color?.let { window.setBackgroundDrawable(it.toDrawable()) }
        WindowCompat.getInsetsController(window, window.decorView).run {
            isAppearanceLightStatusBars = light
            isAppearanceLightNavigationBars = light
        }
    }

    @JvmStatic
    private external fun nativeInit()
}
