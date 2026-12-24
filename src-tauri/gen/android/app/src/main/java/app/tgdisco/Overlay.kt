package app.tgdisco

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.graphics.PixelFormat
import android.graphics.drawable.GradientDrawable
import android.provider.Settings
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.abs
import org.json.JSONObject

/**
 * Окошко поверх игр: кто в канале и кто говорит. Его можно перетащить, а касание открывает
 * TgDisco. Пока открыт сам TgDisco, окошко прячется.
 */
internal object Overlay {
    private var view: LinearLayout? = null
    private var place = WindowManager.LayoutParams()
    private var corner = ""
    private var content: JSONObject? = null
    private var appVisible = false

    /** `null` убирает окошко. */
    fun show(context: Context, next: JSONObject?) {
        mainThread.post {
            content = next
            refresh(context.applicationContext)
        }
    }

    fun setAppVisible(context: Context, visible: Boolean) {
        appVisible = visible
        refresh(context.applicationContext)
    }

    private fun refresh(context: Context) {
        val manager = context.getSystemService(WindowManager::class.java)
        val now = content
        if (now == null || appVisible || !Settings.canDrawOverlays(context)) {
            view?.let(manager::removeView)
            view = null
            return
        }
        val box = view ?: open(context, manager)
        if (corner != now.getString("corner")) {
            corner = now.getString("corner")
            place.x = context.dp(12)
            place.y = context.dp(48)
            place.gravity = gravity(corner)
            manager.updateViewLayout(box, place)
        }
        box.alpha = now.getDouble("opacity").toFloat()
        fill(box, now)
    }

    private fun gravity(corner: String): Int {
        val vertical = if (corner.startsWith("bottom")) Gravity.BOTTOM else Gravity.TOP
        val horizontal = if (corner.endsWith("right")) Gravity.RIGHT else Gravity.LEFT
        return vertical or horizontal
    }

    private fun open(context: Context, manager: WindowManager): LinearLayout {
        val box = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            val pad = context.dp(8)
            setPadding(pad, pad / 2, pad, pad / 2)
            background = GradientDrawable().apply {
                setColor(0xE6141C1F.toInt())
                cornerRadius = context.dp(12).toFloat()
            }
        }
        // Место, куда окошко перетащили, сохраняется до конца работы приложения.
        place = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            PixelFormat.TRANSLUCENT,
        ).also {
            it.gravity = place.gravity
            it.x = place.x
            it.y = place.y
        }
        letMove(box, manager)
        manager.addView(box, place)
        view = box
        return box
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun letMove(box: View, manager: WindowManager) {
        val slop = ViewConfiguration.get(box.context).scaledTouchSlop
        var from = 0f to 0f
        var start = 0 to 0
        var moved = false
        box.setOnTouchListener { _, event ->
            val (dx, dy) = event.rawX - from.first to event.rawY - from.second
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    from = event.rawX to event.rawY
                    start = place.x to place.y
                    moved = false
                }
                MotionEvent.ACTION_MOVE -> {
                    moved = moved || abs(dx) > slop || abs(dy) > slop
                    if (moved) {
                        // Отсчёт идёт от выбранного угла, поэтому справа и снизу знак обратный.
                        val right = place.gravity and Gravity.RIGHT == Gravity.RIGHT
                        val bottom = place.gravity and Gravity.BOTTOM == Gravity.BOTTOM
                        place.x = maxOf(0, start.first + (if (right) -dx else dx).toInt())
                        place.y = maxOf(0, start.second + (if (bottom) -dy else dy).toInt())
                        manager.updateViewLayout(box, place)
                    }
                }
                MotionEvent.ACTION_UP -> if (!moved) openApp(box.context)
            }
            true
        }
    }

    private fun openApp(context: Context) {
        val intent = Intent(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        context.startActivity(intent)
    }

    private fun fill(box: LinearLayout, content: JSONObject) {
        val people = content.getJSONArray("people").objects()
        while (box.childCount > people.size) box.removeViewAt(box.childCount - 1)
        while (box.childCount < people.size) box.addView(row(box.context))
        people.forEachIndexed { index, person ->
            val speaking = person.getBoolean("speaking")
            val muted = person.getBoolean("muted")
            val row = box.getChildAt(index) as LinearLayout
            (row.getChildAt(0).background as GradientDrawable).setColor(
                box.context.getColor(
                    when {
                        speaking -> R.color.accent
                        muted -> R.color.danger
                        else -> android.R.color.darker_gray
                    },
                ),
            )
            (row.getChildAt(1) as TextView).apply {
                text = person.getString("name")
                alpha = if (speaking) 1f else 0.7f
            }
        }
    }

    private fun row(context: Context) = LinearLayout(context).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, context.dp(4), 0, context.dp(4))
        val dot = View(context).apply {
            background = GradientDrawable().apply { shape = GradientDrawable.OVAL }
        }
        val size = context.dp(10)
        addView(dot, LinearLayout.LayoutParams(size, size).apply { marginEnd = context.dp(8) })
        addView(
            TextView(context).apply {
                setTextColor(0xFFE6EEEC.toInt())
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                maxLines = 1
                maxWidth = context.dp(160)
                ellipsize = TextUtils.TruncateAt.END
            },
        )
    }

    private fun Context.dp(value: Int) = (value * resources.displayMetrics.density).toInt()
}
