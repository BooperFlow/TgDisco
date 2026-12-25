package app.tgdisco

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Shader
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.RemoteInput
import androidx.core.graphics.createBitmap
import androidx.core.graphics.drawable.IconCompat
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import kotlin.concurrent.thread
import org.json.JSONObject

/**
 * Уведомления о сообщениях. Что и когда показать, решает Rust (`src-tauri/src/notify`); имена и
 * сигнатуры методов здесь и там должны совпадать.
 */
object Notifier {
    private const val TAG = "TgDisco.Notifier"
    private const val LOUD = "messages"
    private const val QUIET = "messages_quiet"
    private const val CALLS = "calls"
    private const val NOTIFICATION = 3
    private const val RINGING = 4

    /** Чуть дольше, чем звонит Telegram: если нас вдруг не предупредят о конце. */
    private const val RING_LIMIT = 95_000L
    private const val ICON = 128

    internal const val EXTRA_CHAT = "chat"
    internal const val EXTRA_TOPIC = "topic"
    internal const val EXTRA_LAST = "last"
    internal const val EXTRA_TEXT = "text"
    internal const val ACTION_REPLY = "app.tgdisco.REPLY"
    internal const val ACTION_READ = "app.tgdisco.READ"
    internal const val ACTION_DISMISS = "app.tgdisco.DISMISS"
    internal const val ACTION_DECLINE = "app.tgdisco.DECLINE"

    private lateinit var app: Context

    /** Первым делом поднимает связь, и всё остальное ждёт её в этой очереди. */
    private val worker = Executors.newSingleThreadExecutor()

    /** Показанное сейчас: после неудачного ответа уведомление возвращается таким, каким было. */
    private val shown = ConcurrentHashMap<String, Notification>()

    /** Кто звонит прямо сейчас. */
    @Volatile
    internal var ringing: JSONObject? = null
        private set

    internal fun start(context: Context) {
        app = context.applicationContext
        manager().createNotificationChannels(
            listOf(
                channel(LOUD, R.string.messages_channel, NotificationManager.IMPORTANCE_HIGH),
                channel(QUIET, R.string.quiet_channel, NotificationManager.IMPORTANCE_LOW),
                channel(CALLS, R.string.ring_channel, NotificationManager.IMPORTANCE_HIGH).apply {
                    val melody = AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                        .build()
                    setSound(
                        RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE), melody,
                    )
                    enableVibration(true)
                    vibrationPattern = longArrayOf(0, 900, 900)
                },
            ),
        )
        nativeInit()
        // Те же папки Tauri выдаёт как app_data_dir и app_cache_dir.
        worker.execute { nativeBoot(app.dataDir.path, app.cacheDir.path) }
    }

    private fun channel(id: String, name: Int, importance: Int) =
        NotificationChannel(id, app.getString(name), importance)

    private fun manager() = app.getSystemService(NotificationManager::class.java)

    private fun tag(chat: Long, topic: Int) = "$chat:$topic"

    // -------------------------------------------------------------- вызывает Rust

    @JvmStatic
    fun show(json: String, alert: Boolean) {
        val card = JSONObject(json)
        val chat = card.getLong("chat")
        val topic = card.optInt("topic")
        val notification = build(card, chat, topic, alert)
        val tag = tag(chat, topic)
        shown[tag] = notification
        manager().notify(tag, NOTIFICATION, notification)
    }

    @JvmStatic
    fun hide(chat: Long, topic: Int) {
        shown.remove(tag(chat, topic))
        manager().cancel(tag(chat, topic), NOTIFICATION)
    }

    /** Входящий звонок; `null` — уже не звонят. */
    @JvmStatic
    fun ring(json: String?) {
        val call = json?.let(::JSONObject)
        ringing = call
        if (call == null) {
            manager().cancel(RINGING)
        } else {
            manager().notify(RINGING, ringNotification(call))
        }
        RingActivity.refresh()
    }

    @JvmStatic
    fun stayConnected(stay: Boolean, notify: Boolean) {
        LinkService.keep(app, stay)
        if (!notify || Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        // Спрашиваем один раз: отказ — тоже ответ, передумать можно в настройках телефона.
        val memory = app.getSharedPreferences("notifier", Context.MODE_PRIVATE)
        val name = Manifest.permission.POST_NOTIFICATIONS
        if (Prompts.granted(app, name) || memory.getBoolean("asked", false)) return
        if (MainActivity.current?.get() == null) return
        memory.edit().putBoolean("asked", true).apply()
        thread { Prompts.request(app, "notifications") }
    }

    @JvmStatic
    fun backgroundAllowed(): Boolean = app.getSystemService(PowerManager::class.java)
        .isIgnoringBatteryOptimizations(app.packageName)

    @JvmStatic
    fun allowBackground(): Boolean {
        if (!backgroundAllowed()) {
            Prompts.openSettings(app, Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
        }
        return backgroundAllowed()
    }

    @JvmStatic
    fun openSettings() {
        val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
            .putExtra(Settings.EXTRA_APP_PACKAGE, app.packageName)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        app.startActivity(intent)
    }

    // -------------------------------------------------------------- вызывает приложение

    internal fun visible(visible: Boolean) = worker.execute { nativeVisible(visible) }

    /** Открыли приложение нажатием на уведомление. */
    internal fun open(intent: Intent?) {
        val chat = intent?.getLongExtra(EXTRA_CHAT, 0L)?.takeIf { it != 0L } ?: return
        val topic = intent.getIntExtra(EXTRA_TOPIC, 0)
        // Повторный запуск с тем же намерением не должен снова прыгать в этот чат.
        intent.removeExtra(EXTRA_CHAT)
        worker.execute { nativeOpen(chat, topic) }
    }

    internal fun act(intent: Intent, done: () -> Unit) {
        if (intent.action == ACTION_DECLINE) {
            CallBridge.control(CallBridge.CONTROL_DECLINE)
            return done()
        }
        val chat = intent.getLongExtra(EXTRA_CHAT, 0L)
        val topic = intent.getIntExtra(EXTRA_TOPIC, 0)
        val last = intent.getIntExtra(EXTRA_LAST, 0)
        val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(EXTRA_TEXT)
        worker.execute {
            when (intent.action) {
                ACTION_DISMISS -> {
                    shown.remove(tag(chat, topic))
                    nativeDismissed(chat, topic)
                    done()
                }
                // Ответ Telegram ждём отдельно, чтобы не задерживать остальных.
                ACTION_READ -> thread { nativeRead(chat, topic, last); done() }
                ACTION_REPLY -> thread {
                    val sent = nativeReply(chat, topic, last, text?.toString().orEmpty())
                    if (!sent) replyFailed(tag(chat, topic))
                    done()
                }
                else -> done()
            }
        }
    }

    /** Без повторного показа система вечно крутила бы «отправляется». */
    private fun replyFailed(tag: String) {
        shown[tag]?.let { manager().notify(tag, NOTIFICATION, it) }
        mainThread.post { Toast.makeText(app, R.string.reply_failed, Toast.LENGTH_LONG).show() }
    }

    // -------------------------------------------------------------- вид уведомления

    private fun build(card: JSONObject, chat: Long, topic: Int, alert: Boolean): Notification {
        val group = card.getBoolean("group")
        val title = card.getString("title")
        val me = Person.Builder().setName(app.getString(R.string.me)).build()
        val style = NotificationCompat.MessagingStyle(me).setGroupConversation(group)
        if (group) style.conversationTitle = title
        val lines = card.getJSONArray("lines")
        var last = 0
        for (index in 0 until lines.length()) {
            val line = lines.getJSONObject(index)
            last = maxOf(last, line.getInt("id"))
            val author = Person.Builder()
                .setName(line.getString("author"))
                .setIcon(picture(line)?.let(IconCompat::createWithBitmap))
                .build()
            style.addMessage(line.getString("text"), line.getLong("date") * 1000, author)
        }
        val builder = NotificationCompat.Builder(app, if (card.getBoolean("quiet")) QUIET else LOUD)
            .setSmallIcon(R.drawable.ic_message)
            .setColor(app.getColor(R.color.accent))
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setStyle(style)
            .setAutoCancel(true)
            .setSilent(!alert)
            .setContentIntent(openIntent(chat, topic))
            .setDeleteIntent(action(ACTION_DISMISS, chat, topic, last))
            .addAction(replyAction(chat, topic, last))
            .addAction(readAction(chat, topic, last))
        if (group) picture(card)?.let(builder::setLargeIcon)
        return builder.build()
    }

    private fun ringNotification(call: JSONObject): Notification {
        val video = call.getBoolean("video")
        val person = Person.Builder()
            .setName(call.getString("name"))
            .setIcon(picture(call)?.let(IconCompat::createWithBitmap))
            .setImportant(true)
            .build()
        val screen = { action: String ->
            PendingIntent.getActivity(
                app, RINGING, RingActivity.intent(app, action), PendingIntent.FLAG_IMMUTABLE,
            )
        }
        val decline = PendingIntent.getBroadcast(
            app, RINGING, Intent(app, NotifyReceiver::class.java).setAction(ACTION_DECLINE),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val style = NotificationCompat.CallStyle
            .forIncomingCall(person, decline, screen(RingActivity.ACTION_ANSWER))
            .setIsVideo(video)
        val open = screen(RingActivity.ACTION_SHOW)
        val notification = NotificationCompat.Builder(app, CALLS)
            .setSmallIcon(R.drawable.ic_voice)
            .setColor(app.getColor(R.color.accent))
            .setContentText(app.getString(if (video) R.string.ring_video else R.string.ring_voice))
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setPriority(NotificationCompat.PRIORITY_MAX)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setOngoing(true)
            .setTimeoutAfter(RING_LIMIT)
            .setContentIntent(open)
            .setFullScreenIntent(open, true)
            .setStyle(style)
            .build()
        // Мелодия повторяется, пока не ответят.
        notification.flags = notification.flags or Notification.FLAG_INSISTENT
        return notification
    }

    private fun replyAction(chat: Long, topic: Int, last: Int): NotificationCompat.Action {
        val hint = app.getString(R.string.reply)
        return NotificationCompat.Action.Builder(
            R.drawable.ic_message, hint, action(ACTION_REPLY, chat, topic, last),
        )
            .addRemoteInput(RemoteInput.Builder(EXTRA_TEXT).setLabel(hint).build())
            .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
            .setShowsUserInterface(false)
            .build()
    }

    private fun readAction(chat: Long, topic: Int, last: Int) = NotificationCompat.Action.Builder(
        R.drawable.ic_message, app.getString(R.string.mark_read),
        action(ACTION_READ, chat, topic, last),
    )
        .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_MARK_AS_READ)
        .setShowsUserInterface(false)
        .build()

    /** Разные чаты — разные `identifier` и номера: иначе система сочтёт намерения одинаковыми. */
    private fun openIntent(chat: Long, topic: Int) = PendingIntent.getActivity(
        app, tag(chat, topic).hashCode(),
        Intent(app, MainActivity::class.java)
            .setAction("app.tgdisco.OPEN:${tag(chat, topic)}")
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(EXTRA_CHAT, chat)
            .putExtra(EXTRA_TOPIC, topic),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    private fun action(name: String, chat: Long, topic: Int, last: Int): PendingIntent {
        // В ответ система дописывает введённый текст, поэтому это намерение изменяемое.
        val change = when {
            name != ACTION_REPLY -> PendingIntent.FLAG_IMMUTABLE
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> PendingIntent.FLAG_MUTABLE
            else -> 0
        }
        return PendingIntent.getBroadcast(
            app, tag(chat, topic).hashCode(),
            Intent(app, NotifyReceiver::class.java)
                .setAction(name)
                .putExtra(EXTRA_CHAT, chat)
                .putExtra(EXTRA_TOPIC, topic)
                .putExtra(EXTRA_LAST, last),
            PendingIntent.FLAG_UPDATE_CURRENT or change,
        )
    }

    internal fun picture(from: JSONObject): Bitmap? {
        if (from.isNull("avatar")) return null
        val source = BitmapFactory.decodeFile(from.getString("avatar")) ?: return null
        val round = createBitmap(ICON, ICON)
        val scale = ICON.toFloat() / minOf(source.width, source.height)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        paint.shader = BitmapShader(source, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP).apply {
            setLocalMatrix(
                Matrix().apply {
                    setScale(scale, scale)
                    postTranslate(
                        (ICON - source.width * scale) / 2,
                        (ICON - source.height * scale) / 2,
                    )
                },
            )
        }
        Canvas(round).drawCircle(ICON / 2f, ICON / 2f, ICON / 2f, paint)
        return round
    }

    internal fun warn(text: String) = Log.w(TAG, text)

    @JvmStatic
    private external fun nativeInit()

    @JvmStatic
    private external fun nativeBoot(data: String, cache: String)

    @JvmStatic
    private external fun nativeVisible(visible: Boolean)

    @JvmStatic
    private external fun nativeOpen(chat: Long, topic: Int)

    @JvmStatic
    private external fun nativeDismissed(chat: Long, topic: Int)

    @JvmStatic
    private external fun nativeRead(chat: Long, topic: Int, last: Int)

    @JvmStatic
    private external fun nativeReply(chat: Long, topic: Int, last: Int, text: String): Boolean
}

/** Кнопки уведомлений. Работают, даже если приложение выгружено: система поднимет его сама. */
class NotifyReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val pending = goAsync()
        Notifier.act(intent) { pending.finish() }
    }
}
