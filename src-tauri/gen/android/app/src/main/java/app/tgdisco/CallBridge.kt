package app.tgdisco

import android.content.ContentValues
import android.content.Context
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.media.MediaScannerConnection
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.util.Log
import android.webkit.MimeTypeMap
import io.github.pytgcalls.ConnectionKind
import io.github.pytgcalls.ConnectionMode
import io.github.pytgcalls.ConnectionState
import io.github.pytgcalls.NTgCalls
import io.github.pytgcalls.VideoRotation
import io.github.pytgcalls.media.AudioDescription
import io.github.pytgcalls.media.Format
import io.github.pytgcalls.media.MediaDescription
import io.github.pytgcalls.media.MediaSource
import io.github.pytgcalls.media.StreamDevice
import io.github.pytgcalls.media.StreamMode
import io.github.pytgcalls.media.StreamStatus
import io.github.pytgcalls.media.VideoDescription
import io.github.pytgcalls.models.Codec
import io.github.pytgcalls.models.Frame
import io.github.pytgcalls.models.FrameData
import io.github.pytgcalls.models.MediaSegmentPartStatus
import io.github.pytgcalls.models.MediaSegmentQuality
import io.github.pytgcalls.models.SsrcGroup
import io.github.pytgcalls.p2p.DhConfig
import io.github.pytgcalls.p2p.RTCServer
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import org.json.JSONArray
import org.json.JSONObject
import org.webrtc.ContextUtils

/**
 * Звонок со стороны Android. Методы вызывает Rust (`crates/calls/src/android.rs`) из рабочих
 * потоков; имена и сигнатуры здесь и там должны совпадать.
 */
object CallBridge {
    private const val TAG = "TgDisco.Calls"
    private const val SAMPLE_RATE = 48_000

    const val CONTROL_TOGGLE_MUTE = 0
    const val CONTROL_LEAVE = 1
    const val CONTROL_ANSWER = 2
    const val CONTROL_DECLINE = 3

    private const val MEDIA_MICROPHONE = 0
    private const val MEDIA_CAMERA = 1
    private const val MEDIA_SCREEN = 2

    /** Под этим номером Rust ждёт собеседника личного звонка; настоящие там случайны. */
    private const val PEER = 1L

    private const val SOURCE_REMOTE = 0
    private const val SOURCE_OWN_CAMERA = 1
    private const val SOURCE_OWN_SCREEN = 2

    private lateinit var app: Context

    /** Библиотека весит десятки мегабайт, поэтому поднимается только к первому звонку. */
    private val engine: NTgCalls by lazy {
        ContextUtils.initialize(app)
        NTgCalls().also(::listen)
    }

    private val pcm =
        FrameData(0, VideoRotation.VIDEO_ROTATION_0, 0, 0, Codec.PCM, false)

    internal fun start(context: Context) {
        app = context.applicationContext
        nativeInit()
    }

    private fun listen(calls: NTgCalls) {
        calls.onConnectionChange { chat, info ->
            val state = when (info.state) {
                ConnectionState.CONNECTING -> 0
                ConnectionState.CONNECTED -> 1
                ConnectionState.FAILED, ConnectionState.TIMEOUT -> 2
                else -> 3
            }
            nativeConnection(chat, info.kind == ConnectionKind.PRESENTATION, state)
        }
        calls.onFrames { chat, mode, device, frames -> deliver(chat, mode, device, frames) }
        calls.onSignalingData { chat, data -> nativeSignal(chat, data) }
        calls.onRemoteSourceChange { chat, source ->
            val media = when (source.device) {
                StreamDevice.MICROPHONE -> MEDIA_MICROPHONE
                StreamDevice.CAMERA -> MEDIA_CAMERA
                StreamDevice.SCREEN -> MEDIA_SCREEN
                else -> null
            }
            if (media != null && isDirect(chat)) {
                nativePeerMedia(chat, media, source.state == StreamStatus.ACTIVE)
            }
        }
        calls.onStreamEnd { chat, _, device ->
            if (device == StreamDevice.CAMERA) nativeCaptureEnded(chat, false)
        }
        calls.onRequestParticipants { chat, _ -> nativeUnknownSpeaker(chat) }
        calls.onRequestBroadcastTimestamp { chat -> nativeBroadcastTime(chat) }
        calls.onRequestBroadcastPart { chat, part ->
            val quality = when (part.quality) {
                MediaSegmentQuality.FULL -> 2
                MediaSegmentQuality.MEDIUM -> 1
                else -> 0
            }
            nativeBroadcastPart(
                chat, part.segment_id, part.part_id, part.limit, part.timestamp,
                part.quality_update, part.channel_id, quality,
            )
        }
    }

    /** У людей номера положительные, у групп отрицательные. */
    private fun isDirect(chat: Long) = chat > 0

    private fun deliver(chat: Long, mode: StreamMode, device: StreamDevice, frames: List<Frame>) {
        val remote = mode == StreamMode.PLAYBACK
        val number = { ssrc: Long -> if (isDirect(chat)) PEER else ssrc }
        if (device == StreamDevice.MICROPHONE || device == StreamDevice.SPEAKER) {
            if (remote) {
                val sound = frames.filter { it.frame_data.codec == Codec.PCM }
                nativeAudio(
                    LongArray(sound.size) { number(sound[it].ssrc) },
                    Array(sound.size) { sound[it].data },
                )
            }
            return
        }
        val source = when {
            remote -> SOURCE_REMOTE
            device == StreamDevice.CAMERA -> SOURCE_OWN_CAMERA
            // Свой экран приходит не отсюда, а прямо из [ScreenShare].
            else -> return
        }
        for (frame in frames) {
            val info = frame.frame_data
            if (info.codec != Codec.I420) continue
            val rotation = when (info.rotation) {
                VideoRotation.VIDEO_ROTATION_90 -> 90
                VideoRotation.VIDEO_ROTATION_180 -> 180
                VideoRotation.VIDEO_ROTATION_270 -> 270
                else -> 0
            }
            nativeVideo(
                source, number(frame.ssrc), info.width, info.height, rotation, frame.data,
            )
        }
    }

    // ------------------------------------------------------------------ личный звонок

    @JvmStatic
    fun protocol(): String {
        val ours = NTgCalls.getProtocol()
        return JSONObject()
            .put("min_layer", ours.min_layer)
            .put("max_layer", ours.max_layer)
            .put("udp_p2p", ours.udp_p2p)
            .put("udp_reflector", ours.udp_reflector)
            .put("versions", JSONArray(ours.library_versions))
            .toString()
    }

    @JvmStatic
    fun createDirect(
        user: Long, g: Int, p: ByteArray, random: ByteArray, keyHash: ByteArray?,
    ): ByteArray {
        engine.createP2pCall(user)
        return engine.initExchange(user, DhConfig(g, p, random), keyHash)
    }

    /** Отпечаток ключа (восемь байт) и следом своя половина. */
    @JvmStatic
    fun exchange(user: Long, key: ByteArray, fingerprint: Long): ByteArray {
        val ready = engine.exchangeKeys(user, key, fingerprint)
        return ByteBuffer.allocate(Long.SIZE_BYTES + ready.g_a_or_b.size)
            .putLong(ready.key_fingerprint)
            .put(ready.g_a_or_b)
            .array()
    }

    @JvmStatic
    fun connectDirect(user: Long, route: String) {
        val json = JSONObject(route)
        val servers = json.getJSONArray("servers").objects().map { server ->
            val tag = server.optJSONArray("peer_tag")
            RTCServer(
                server.getLong("id"), server.getString("ipv4"), server.getString("ipv6"),
                server.getInt("port"), server.text("username"), server.text("password"),
                server.getBoolean("turn"), server.getBoolean("stun"), server.getBoolean("tcp"),
                tag?.let { ByteArray(it.length()) { index -> it.getInt(index).toByte() } },
            )
        }
        val versions = json.getJSONArray("versions")
        engine.connectP2p(
            user, servers, List(versions.length()) { versions.getString(it) },
            json.getBoolean("direct"), json.text("parameters"),
        )
    }

    private fun JSONObject.text(name: String): String? =
        if (isNull(name)) null else getString(name)

    @JvmStatic
    fun signal(user: Long, data: ByteArray) = engine.sendSignalingData(user, data)

    @JvmStatic
    fun emojis(user: Long): String = engine.getEmojisFingerprint(user)

    // ------------------------------------------------------------------ звонок

    @JvmStatic
    fun create(chat: Long): String = engine.createCall(chat)

    @JvmStatic
    fun connect(chat: Long, params: String, presentation: Boolean) =
        engine.connect(chat, params, presentation)

    @JvmStatic
    fun initPresentation(chat: Long): String = engine.initPresentation(chat)

    @JvmStatic
    fun stopPresentation(chat: Long) = engine.stopPresentation(chat)

    @JvmStatic
    fun stop(chat: Long) {
        ScreenShare.stop()
        engine.stop(chat)
    }

    @JvmStatic
    fun setMuted(chat: Long, muted: Boolean) {
        if (muted) engine.mute(chat) else engine.unmute(chat)
    }

    @JvmStatic
    fun mode(chat: Long): Int = when (engine.getConnectionMode(chat)) {
        ConnectionMode.NONE -> 0
        ConnectionMode.RTC -> 1
        else -> 2
    }

    /** Экран снимает [ScreenShare], а камеру — сама библиотека. */
    @JvmStatic
    fun setCapture(chat: Long, config: String) {
        val json = JSONObject(config)
        val camera = json.optJSONObject("camera")
        val screen = json.optJSONObject("screen")
        if (screen == null) ScreenShare.stop()
        CallService.setCamera(camera != null)

        val size = screen?.let {
            ScreenShare.configure(app, it.getInt("width"), it.getInt("height"), it.getInt("fps"))
        }
        val media = MediaDescription(
            externalAudio(1, json.getInt("voiceBitrate")),
            if (json.getBoolean("systemAudio")) {
                externalAudio(2, json.getInt("systemBitrate"))
            } else {
                null
            },
            camera?.let {
                video(
                    MediaSource.DEVICE, it.getInt("width"), it.getInt("height"),
                    it.getInt("fps"), it.getString("device"),
                )
            },
            size?.let {
                video(MediaSource.EXTERNAL, it.width, it.height, screen.getInt("fps"), "")
            },
        )
        engine.setStreamSources(chat, StreamMode.CAPTURE, media)
        if (screen != null) ScreenShare.start(chat)
    }

    /** Просит отдавать звук и видео участников в события; размер кадров — исходный. */
    @JvmStatic
    fun enablePlayback(chat: Long) {
        val video = video(MediaSource.EXTERNAL, 0, 0, 60, "")
        val media = MediaDescription(externalAudio(2, 64_000), null, video, video)
        engine.setStreamSources(chat, StreamMode.PLAYBACK, media)
    }

    private fun externalAudio(channels: Int, bitrate: Int) = AudioDescription(
        // Без явного формата библиотека считает внешний звук уже сжатым в Opus.
        MediaSource.EXTERNAL, SAMPLE_RATE, channels, "", true, bitrate, Format.PCM, null,
    )

    private fun video(source: MediaSource, width: Int, height: Int, fps: Int, input: String) =
        VideoDescription(
            // То же с видео: сжатым она сочла бы и снимок экрана, и чужие кадры отдала бы сжатыми.
            source, width, height, fps, input, true,
            Format.I420.takeIf { source == MediaSource.EXTERNAL }, null, null, null, true,
        )

    @JvmStatic
    fun addVideo(chat: Long, user: Long, endpoint: String, groups: String): Int {
        val list = JSONArray(groups).objects().map { group ->
            val ssrcs = group.getJSONArray("ssrcs")
            SsrcGroup(group.getString("semantics"), List(ssrcs.length()) { ssrcs.getInt(it) })
        }
        return engine.addIncomingVideo(chat, user, endpoint, list)
    }

    @JvmStatic
    fun removeVideo(chat: Long, endpoint: String) {
        engine.removeIncomingVideo(chat, endpoint)
    }

    @JvmStatic
    fun sendAudio(chat: Long, system: Boolean, data: ByteArray) {
        val device = if (system) StreamDevice.SPEAKER else StreamDevice.MICROPHONE
        engine.sendExternalFrame(chat, device, data, pcm)
    }

    internal fun sendScreen(chat: Long, width: Int, height: Int, data: ByteArray) {
        val info = FrameData(
            System.currentTimeMillis(), VideoRotation.VIDEO_ROTATION_0, width, height,
            Codec.I420, false,
        )
        // Пока библиотека переключает источники, кадр могут не принять — следующий пройдёт.
        runCatching { engine.sendExternalFrame(chat, StreamDevice.SCREEN, data, info) }
            .onFailure { Log.d(TAG, "кадр экрана пропущен: $it") }
    }

    /** Свой стрим в интерфейсе. */
    internal fun previewScreen(width: Int, height: Int, data: ByteArray) =
        nativeVideo(SOURCE_OWN_SCREEN, 0, width, height, 0, data)

    @JvmStatic
    fun sendTime(chat: Long, time: Long) = engine.sendBroadcastTimestamp(chat, time)

    @JvmStatic
    fun sendPart(
        chat: Long,
        segment: Long,
        part: Int,
        status: Int,
        qualityUpdate: Boolean,
        data: ByteArray?,
    ) {
        val result = when (status) {
            0 -> MediaSegmentPartStatus.NOT_READY
            1 -> MediaSegmentPartStatus.RESYNC_NEEDED
            else -> MediaSegmentPartStatus.SUCCESS
        }
        engine.sendBroadcastPart(chat, segment, part, result, qualityUpdate, data)
    }

    // ------------------------------------------------------------------ телефон

    @JvmStatic
    fun videoSources(): String {
        val manager = app.getSystemService(CameraManager::class.java)
        val cameras = JSONArray()
        for (id in manager.cameraIdList) {
            val facing =
                manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING)
            val name = when (facing) {
                CameraCharacteristics.LENS_FACING_FRONT -> app.getString(R.string.front_camera)
                CameraCharacteristics.LENS_FACING_BACK -> app.getString(R.string.back_camera)
                else -> app.getString(R.string.other_camera, id)
            }
            val twins = cameras.objects().count { it.getString("name").startsWith(name) }
            cameras.put(source(id, if (twins == 0) name else "$name ${twins + 1}"))
        }
        return JSONObject()
            .put("screens", JSONArray().put(source("screen", app.getString(R.string.phone_screen))))
            .put("cameras", cameras)
            .toString()
    }

    private fun source(id: String, name: String) =
        JSONObject().put("id", JSONObject().put("id", id).toString()).put("name", name)

    /** Состояние разговора для сервиса и уведомления; `null` — разговор окончен. */
    @JvmStatic
    fun setCallState(state: String?) = CallService.update(app, state?.let(::JSONObject))

    @JvmStatic
    fun requestPermission(kind: String): Boolean = Prompts.request(app, kind)

    @JvmStatic
    fun setOverlay(content: String?) = Overlay.show(app, content?.let(::JSONObject))

    /** Переносит скачанный файл в общую папку «Загрузки» и говорит, где он теперь. */
    @JvmStatic
    fun saveDownload(path: String, name: String): String {
        val file = File(path)
        val type = MimeTypeMap.getSingleton()
            .getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return saveLegacy(file, name, type)

        val resolver = app.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, type)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val target = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: throw IOException("папка «Загрузки» недоступна")
        try {
            resolver.openOutputStream(target)!!.use { out ->
                file.inputStream().use { it.copyTo(out) }
            }
        } catch (error: IOException) {
            resolver.delete(target, null, null)
            throw error
        }
        val done = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
        resolver.update(target, done, null, null)
        return "${Environment.DIRECTORY_DOWNLOADS}/$name"
    }

    private fun saveLegacy(file: File, name: String, type: String): String {
        if (!Prompts.request(app, "storage")) throw IOException("нет доступа к папке «Загрузки»")
        @Suppress("DEPRECATION")
        val folder = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        folder.mkdirs()
        val (stem, ending) = name.substringBeforeLast('.') to name.substringAfterLast('.', "")
        val target = generateSequence(0) { it + 1 }
            .map { n ->
                if (n == 0) name else "$stem ($n)" + if (ending.isEmpty()) "" else ".$ending"
            }
            .map { File(folder, it) }
            .first { !it.exists() }
        file.copyTo(target)
        MediaScannerConnection.scanFile(app, arrayOf(target.path), arrayOf(type), null)
        return "${folder.name}/${target.name}"
    }

    @JvmStatic
    fun isMetered(): Boolean = Updater.isMetered(app)

    @JvmStatic
    fun fetchText(url: String): String = Updater.fetchText(url)

    @JvmStatic
    fun downloadUpdate(url: String): String = Updater.download(app, url)

    @JvmStatic
    fun installUpdate(path: String?) = Updater.install(app, checkNotNull(path))

    /** Кнопки уведомления. */
    internal fun control(action: Int) = nativeControl(action)

    internal fun screenEnded(chat: Long) = nativeCaptureEnded(chat, true)

    @JvmStatic
    private external fun nativeInit()

    @JvmStatic
    private external fun nativeConnection(chat: Long, presentation: Boolean, state: Int)

    @JvmStatic
    private external fun nativeAudio(ssrcs: LongArray, frames: Array<ByteArray>)

    @JvmStatic
    private external fun nativeVideo(
        source: Int, ssrc: Long, width: Int, height: Int, rotation: Int, data: ByteArray,
    )

    @JvmStatic
    private external fun nativeBroadcastTime(chat: Long)

    @JvmStatic
    private external fun nativeBroadcastPart(
        chat: Long, segment: Long, part: Int, limit: Int, timestamp: Long,
        qualityUpdate: Boolean, channel: Int, quality: Int,
    )

    @JvmStatic
    private external fun nativeUnknownSpeaker(chat: Long)

    @JvmStatic
    private external fun nativeCaptureEnded(chat: Long, screen: Boolean)

    @JvmStatic
    private external fun nativeControl(action: Int)

    @JvmStatic
    private external fun nativeSignal(chat: Long, data: ByteArray)

    @JvmStatic
    private external fun nativePeerMedia(chat: Long, media: Int, active: Boolean)
}

internal fun JSONArray.objects(): List<JSONObject> = List(length()) { getJSONObject(it) }
