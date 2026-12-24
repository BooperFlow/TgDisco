package app.tgdisco

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import android.widget.Toast
import androidx.annotation.OptIn
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import java.io.IOException
import kotlin.concurrent.thread
import org.json.JSONObject

/**
 * Музыка, голосовые и видео. Методы вызывает Rust (`src-tauri/src/player.rs`); имена и сигнатуры
 * здесь и там должны совпадать. Всё, что касается проигрывателя, идёт в главном потоке.
 */
object PlayerBridge {
    private const val TAG = "TgDisco.Player"
    private const val TICK = 500L

    private lateinit var app: Context
    private var connecting: ListenableFuture<MediaController>? = null
    private var controller: MediaController? = null

    private val tick = object : Runnable {
        override fun run() {
            report()
            if (controller?.isPlaying == true) mainThread.postDelayed(this, TICK)
        }
    }

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            mainThread.removeCallbacks(tick)
            tick.run()
        }

        override fun onPlayerError(error: PlaybackException) {
            Log.w(TAG, "звук: ${error.errorCodeName}")
            nativeFailed(error.errorCodeName)
        }
    }

    internal fun start(context: Context) {
        app = context.applicationContext
        nativeInit()
    }

    // -------------------------------------------------------------- вызывает Rust

    /** Очередь звуков; начинаем с первого. */
    @JvmStatic
    fun play(json: String) = onPlayer { player ->
        val queue = JSONObject(json)
        val tracks = queue.getJSONArray("tracks")
        val items = (0 until tracks.length()).map { item(tracks.getJSONObject(it)) }
        player.setMediaItems(items)
        player.setPlaybackSpeed(queue.optDouble("speed", 1.0).toFloat())
        player.prepare()
        player.play()
    }

    private fun item(track: JSONObject): MediaItem {
        val key = track.getString("key")
        val about = MediaMetadata.Builder()
            .setTitle(track.getString("title"))
            .setArtist(track.getString("artist"))
            .setIsPlayable(true)
            .build()
        return MediaItem.Builder()
            .setMediaId(key)
            .setUri(address(key))
            .setMediaMetadata(about)
            .build()
    }

    internal fun address(key: String): Uri = Uri.fromParts("tgdisco", key, null)

    @JvmStatic
    fun control(action: String, value: Double) {
        mainThread.post {
            // Управлять нечем: проигрыватель уже закрыт.
            val player = controller?.takeIf { it.isConnected } ?: return@post
            when (action) {
                "toggle" -> if (player.isPlaying) player.pause() else resume(player)
                "pause" -> player.pause()
                "seek" -> player.seekTo((value * 1000).toLong())
                "speed" -> player.setPlaybackSpeed(value.toFloat())
                "stop" -> {
                    player.stop()
                    player.clearMediaItems()
                    forget()
                }
            }
        }
    }

    /** После ошибки или конца очереди одного `play` мало. */
    private fun resume(player: Player) {
        if (player.playbackState == Player.STATE_ENDED) player.seekToDefaultPosition(0)
        player.prepare()
        player.play()
    }

    @JvmStatic
    fun video(json: String) {
        val video = JSONObject(json)
        val intent = Intent(app, VideoActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .putExtra(VideoActivity.EXTRA_KEY, video.getString("key"))
            .putExtra(VideoActivity.EXTRA_TITLE, video.getString("title"))
            .putExtra(VideoActivity.EXTRA_NAME, video.getString("name"))
        mainThread.post { app.startActivity(intent) }
    }

    // -------------------------------------------------------------- проигрыватель

    private fun onPlayer(action: (Player) -> Unit) {
        mainThread.post {
            if (controller?.isConnected == false) forget()
            controller?.let { return@post action(it) }
            val token = SessionToken(app, ComponentName(app, PlayerService::class.java))
            val future = connecting
                ?: MediaController.Builder(app, token).buildAsync().also { connecting = it }
            future.addListener({
                val ready = runCatching { future.get() }.getOrElse { error ->
                    Log.w(TAG, "проигрыватель не запустился: $error")
                    nativeFailed("служба не запустилась")
                    return@addListener forget()
                }
                if (controller !== ready) {
                    controller = ready
                    ready.addListener(listener)
                }
                action(ready)
            }, ContextCompat.getMainExecutor(app))
        }
    }

    /** Без подключённого управления служба завершается и отпускает звук. */
    private fun forget() {
        mainThread.removeCallbacks(tick)
        controller?.run {
            removeListener(listener)
            release()
        }
        controller = null
        connecting = null
        nativeState(null)
    }

    /** Состояние для интерфейса; `null` — ничего не играет. */
    private fun report() {
        val player = controller ?: return
        val item = player.currentMediaItem
        if (item == null) {
            nativeState(null)
            return
        }
        val length = player.duration.takeIf { it != C.TIME_UNSET } ?: 0L
        val state = JSONObject()
            .put("key", item.mediaId)
            .put("title", item.mediaMetadata.title?.toString().orEmpty())
            .put("artist", item.mediaMetadata.artist?.toString().orEmpty())
            .put("playing", player.isPlaying)
            .put("loading", player.playWhenReady && player.playbackState == Player.STATE_BUFFERING)
            .put("position", player.currentPosition / 1000.0)
            .put("length", length / 1000.0)
            .put("speed", player.playbackParameters.speed.toDouble())
        nativeState(state.toString())
    }

    internal fun save(key: String, name: String) {
        toast(R.string.saving)
        thread { toast(if (nativeSave(key, name)) R.string.saved else R.string.save_failed) }
    }

    private fun toast(text: Int) {
        mainThread.post { Toast.makeText(app, text, Toast.LENGTH_LONG).show() }
    }

    internal fun size(key: String) = nativeSize(key)

    internal fun part(key: String, index: Int) = nativePart(key, index)

    @JvmStatic
    private external fun nativeInit()

    @JvmStatic
    private external fun nativeState(state: String?)

    @JvmStatic
    private external fun nativeFailed(reason: String)

    /** Длина файла или -1, если он недоступен. */
    @JvmStatic
    private external fun nativeSize(key: String): Long

    @JvmStatic
    private external fun nativePart(key: String, index: Int): ByteArray?

    @JvmStatic
    private external fun nativeSave(key: String, name: String): Boolean
}

/**
 * Читает вложение прямо из Telegram кусками с любого места: видео начинается сразу и
 * перематывается, не дожидаясь загрузки целиком.
 */
@OptIn(UnstableApi::class)
internal class TelegramSource : BaseDataSource(true) {
    private var spec: DataSpec? = null
    private var key = ""
    private var position = 0L
    private var left = 0L
    private var index = -1
    private var part = ByteArray(0)

    override fun open(dataSpec: DataSpec): Long {
        transferInitializing(dataSpec)
        key = dataSpec.uri.schemeSpecificPart
        val size = PlayerBridge.size(key)
        if (size < 0) throw IOException("вложение недоступно")
        if (dataSpec.position > size) throw IOException("за концом файла")
        position = dataSpec.position
        left = size - position
        if (dataSpec.length != C.LENGTH_UNSET.toLong()) left = minOf(left, dataSpec.length)
        spec = dataSpec
        transferStarted(dataSpec)
        return left
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (left == 0L) return C.RESULT_END_OF_INPUT
        val wanted = (position / PART).toInt()
        if (index != wanted) {
            part = PlayerBridge.part(key, wanted) ?: throw IOException("кусок не загрузился")
            index = wanted
        }
        val start = (position % PART).toInt()
        val count = minOf(length.toLong(), left, (part.size - start).toLong()).toInt()
        if (count <= 0) throw IOException("файл короче заявленного")
        part.copyInto(buffer, offset, start, start + count)
        position += count
        left -= count
        bytesTransferred(count)
        return count
    }

    override fun getUri(): Uri? = spec?.uri

    override fun close() {
        if (spec != null) {
            spec = null
            transferEnded()
        }
        index = -1
        part = ByteArray(0)
    }

    companion object {
        /** Столько же отдаёт за раз `media_part` в Rust. */
        private const val PART = 512 * 1024

        val factory = DataSource.Factory { TelegramSource() }
    }
}
