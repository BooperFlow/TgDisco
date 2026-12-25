package app.tgdisco

import android.Manifest
import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowManager
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import java.lang.ref.WeakReference

/**
 * Экран звонка поверх блокировки. Здесь только сам звонок: переписку без разблокировки телефона
 * не увидеть. Все методы — в главном потоке.
 */
class RingActivity : Activity() {
    private lateinit var picture: ImageView
    private lateinit var name: TextView
    private lateinit var status: TextView
    private lateinit var first: Button
    private lateinit var second: Button

    /** Ответили; разговор ещё может только начинаться. */
    private var answered = false
    private var talked = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            setShowWhenLocked(true)
            setTurnScreenOn(true)
        } else {
            @Suppress("DEPRECATION")
            window.addFlags(
                WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED or
                    WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON,
            )
        }
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        setContentView(layout())
        current = WeakReference(this)
        take(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    override fun onDestroy() {
        if (current?.get() === this) current = null
        super.onDestroy()
    }

    private fun take(intent: Intent) {
        if (intent.action == ACTION_ANSWER) answer() else show()
    }

    // ------------------------------------------------------------------ вид

    private fun layout(): View {
        val space = (resources.displayMetrics.density * 24).toInt()
        val page = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            fitsSystemWindows = true
            setBackgroundColor(getColor(R.color.background))
        }
        picture = ImageView(this)
        name = label(28f)
        status = label(16f)
        first = button()
        second = button()
        val buttons = LinearLayout(this).apply {
            setPadding(space, space, space, space * 2)
            for (button in listOf(first, second)) {
                val place = LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f)
                place.setMargins(space / 2, 0, space / 2, 0)
                addView(button, place)
            }
        }
        page.addView(View(this), LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        page.addView(picture, LinearLayout.LayoutParams(space * 5, space * 5))
        page.addView(name, MATCH_PARENT, WRAP_CONTENT)
        page.addView(status, MATCH_PARENT, WRAP_CONTENT)
        page.addView(View(this), LinearLayout.LayoutParams(MATCH_PARENT, 0, 2f))
        page.addView(buttons, MATCH_PARENT, WRAP_CONTENT)
        return page
    }

    private fun label(size: Float) = TextView(this).apply {
        textSize = size
        gravity = Gravity.CENTER
        setTextColor(Color.WHITE)
        setPadding(32, 24, 32, 0)
    }

    private fun button() = Button(this).apply {
        isAllCaps = false
        textSize = 17f
        minHeight = (resources.displayMetrics.density * 56).toInt()
        setTextColor(Color.WHITE)
    }

    private fun Button.become(text: Int, color: Int, press: () -> Unit) {
        setText(text)
        backgroundTintList = ColorStateList.valueOf(getColor(color))
        setOnClickListener { press() }
    }

    private fun show() {
        val ring = Notifier.ringing
        val call = CallService.current()
        when {
            ring != null && !answered -> {
                name.text = ring.getString("name")
                picture.setImageBitmap(Notifier.picture(ring))
                status.setText(if (ring.getBoolean("video")) R.string.ring_video else R.string.ring_voice)
                first.become(R.string.decline, R.color.danger) {
                    CallBridge.control(CallBridge.CONTROL_DECLINE)
                    finish()
                }
                second.become(R.string.answer, R.color.accent, ::answer)
            }
            call != null && answered -> {
                name.text = call.optString("title")
                status.setText(
                    when (call.optString("status")) {
                        "connected" -> R.string.talking
                        "reconnecting" -> R.string.reconnecting
                        else -> R.string.connecting
                    },
                )
                val muted = call.optBoolean("muted")
                first.become(if (muted) R.string.unmute else R.string.mute, R.color.quiet) {
                    CallBridge.control(CallBridge.CONTROL_TOGGLE_MUTE)
                }
                second.become(R.string.hang_up, R.color.danger) {
                    CallBridge.control(CallBridge.CONTROL_LEAVE)
                }
                talked = true
            }
            // Между «ответить» и началом разговора проходит мгновение.
            answered && !talked -> status.setText(R.string.connecting)
            else -> finish()
        }
    }

    // ------------------------------------------------------------------ ответ

    private fun answer() {
        if (Notifier.ringing == null) return finish()
        if (!Prompts.granted(this, Manifest.permission.RECORD_AUDIO)) {
            show()
            return requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 0)
        }
        answered = true
        CallBridge.control(CallBridge.CONTROL_ANSWER)
        if (!getSystemService(KeyguardManager::class.java).isKeyguardLocked) {
            val app = Intent(this, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            startActivity(app)
            return finish()
        }
        show()
        mainThread.postDelayed({ if (!talked) finish() }, START_LIMIT)
    }

    override fun onRequestPermissionsResult(code: Int, names: Array<String>, answers: IntArray) {
        super.onRequestPermissionsResult(code, names, answers)
        if (answers.firstOrNull() == PackageManager.PERMISSION_GRANTED) answer()
    }

    internal companion object {
        const val ACTION_SHOW = "app.tgdisco.RING"
        const val ACTION_ANSWER = "app.tgdisco.ANSWER"
        private const val START_LIMIT = 10_000L

        private var current: WeakReference<RingActivity>? = null

        fun intent(context: Context, action: String): Intent =
            Intent(context, RingActivity::class.java)
                .setAction(action)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

        /** Звонок изменился. */
        fun refresh() {
            mainThread.post { current?.get()?.takeUnless { it.isFinishing }?.show() }
        }
    }
}
