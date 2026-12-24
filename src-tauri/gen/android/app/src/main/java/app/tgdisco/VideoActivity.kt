package app.tgdisco

import android.annotation.SuppressLint
import android.app.PictureInPictureParams
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.util.Rational
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.annotation.OptIn
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.core.view.isVisible
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.PlayerView

/** Видео на весь экран: перемотка двойным касанием, скорость, поворот, окошко поверх всего. */
@OptIn(UnstableApi::class)
class VideoActivity : AppCompatActivity() {
    private lateinit var player: ExoPlayer
    private lateinit var view: PlayerView
    private lateinit var bar: View
    private lateinit var caption: TextView
    private var shape = Rational(16, 9)
    private var resumeOnStart = true

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val sound = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
            .build()
        player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(TelegramSource.factory))
            .setAudioAttributes(sound, true)
            .setHandleAudioBecomingNoisy(true)
            .setSeekBackIncrementMs(JUMP)
            .setSeekForwardIncrementMs(JUMP)
            .build()
        player.addListener(object : Player.Listener {
            override fun onVideoSizeChanged(size: VideoSize) = shaped(size)

            override fun onPlayerError(error: PlaybackException) {
                Toast.makeText(this@VideoActivity, R.string.video_failed, Toast.LENGTH_LONG).show()
            }

            override fun onIsPlayingChanged(isPlaying: Boolean) = updatePictureInPicture()
        })
        build()
        hideSystemBars()
        open(intent, savedInstanceState?.getLong(STATE_POSITION) ?: 0L)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        open(intent, 0L)
    }

    private fun open(intent: Intent, position: Long) {
        val key = intent.getStringExtra(EXTRA_KEY) ?: return finish()
        caption.text = intent.getStringExtra(EXTRA_TITLE)
        player.setMediaItem(MediaItem.fromUri(PlayerBridge.address(key)), position)
        player.prepare()
        player.play()
    }

    // ------------------------------------------------------------------ вид

    private fun build() {
        view = PlayerView(this).apply {
            player = this@VideoActivity.player
            setBackgroundColor(Color.BLACK)
            setShowBuffering(PlayerView.SHOW_BUFFERING_WHEN_PLAYING)
            setShowPreviousButton(false)
            setShowNextButton(false)
            controllerShowTimeoutMs = 3000
            setFullscreenButtonClickListener { wide -> turn(wide) }
        }
        listenForDoubleTaps()
        caption = TextView(this).apply {
            setTextColor(Color.WHITE)
            textSize = 16f
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.MIDDLE
        }
        val row = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.argb(140, 0, 0, 0))
            addView(button(R.drawable.ic_close, R.string.close) { finish() })
            addView(caption, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
            addView(button(R.drawable.ic_download, R.string.save) { save() })
            if (floats()) addView(button(R.drawable.ic_pip, R.string.float_video) { float() })
        }
        bar = row
        view.setControllerVisibilityListener(
            PlayerView.ControllerVisibilityListener { row.visibility = it },
        )
        ViewCompat.setOnApplyWindowInsetsListener(row) { part, insets ->
            val space = insets.getInsets(
                WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.systemBars(),
            )
            part.setPadding(space.left, space.top, space.right, 0)
            insets
        }
        setContentView(
            FrameLayout(this).apply {
                addView(view, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
                addView(row, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.TOP))
            },
        )
    }

    private fun button(icon: Int, name: Int, action: () -> Unit) = ImageButton(this).apply {
        val side = (48 * resources.displayMetrics.density).toInt()
        layoutParams = LinearLayout.LayoutParams(side, side)
        setImageResource(icon)
        setBackgroundColor(Color.TRANSPARENT)
        contentDescription = getString(name)
        setOnClickListener { action() }
    }

    /** Двойное касание слева и справа перематывает, в середине — пауза; одиночное прячет кнопки. */
    @SuppressLint("ClickableViewAccessibility")
    private fun listenForDoubleTaps() {
        val taps = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onDown(event: MotionEvent) = true

            override fun onSingleTapConfirmed(event: MotionEvent): Boolean {
                if (view.isControllerFullyVisible) view.hideController() else view.showController()
                return true
            }

            override fun onDoubleTap(event: MotionEvent): Boolean {
                when {
                    event.x < view.width / 3f -> player.seekBack()
                    event.x > view.width * 2 / 3f -> player.seekForward()
                    player.isPlaying -> player.pause()
                    else -> player.play()
                }
                return true
            }
        })
        view.setOnTouchListener { _, event -> taps.onTouchEvent(event) }
    }

    private fun save() {
        val key = intent.getStringExtra(EXTRA_KEY) ?: return
        PlayerBridge.save(key, intent.getStringExtra(EXTRA_NAME).orEmpty())
    }

    private fun hideSystemBars() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).run {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
    }

    private fun turn(wide: Boolean) {
        requestedOrientation = when {
            !wide -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            shape.numerator >= shape.denominator -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            else -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        }
    }

    // ------------------------------------------------------------------ окошко

    private fun floats() = packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)

    private fun shaped(size: VideoSize) {
        if (size.width == 0 || size.height == 0) return
        // Система не принимает слишком вытянутые окошки.
        val ratio = size.width * size.pixelWidthHeightRatio / size.height
        shape = when {
            ratio > 2.39f -> Rational(239, 100)
            ratio < 0.42f -> Rational(42, 100)
            else -> Rational((ratio * 1000).toInt(), 1000)
        }
        updatePictureInPicture()
    }

    private fun parameters() = PictureInPictureParams.Builder().setAspectRatio(shape).apply {
        // Свернули во время просмотра — видео остаётся окошком само.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setAutoEnterEnabled(player.isPlaying)
    }.build()

    private fun updatePictureInPicture() {
        if (floats()) setPictureInPictureParams(parameters())
    }

    private fun float() {
        // Режим могли запретить в настройках телефона.
        val entered = runCatching { enterPictureInPictureMode(parameters()) }.getOrDefault(false)
        if (!entered) Toast.makeText(this, R.string.float_denied, Toast.LENGTH_LONG).show()
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S && floats() && player.isPlaying) float()
    }

    override fun onPictureInPictureModeChanged(active: Boolean, config: Configuration) {
        super.onPictureInPictureModeChanged(active, config)
        view.useController = !active
        bar.isVisible = !active && view.isControllerFullyVisible
        if (!active) hideSystemBars()
    }

    // ------------------------------------------------------------------ жизнь

    override fun onStart() {
        super.onStart()
        if (resumeOnStart) player.play()
    }

    override fun onStop() {
        // Сюда попадаем и когда окошко закрыли крестиком.
        resumeOnStart = player.playWhenReady
        player.pause()
        super.onStop()
    }

    override fun onSaveInstanceState(state: Bundle) {
        super.onSaveInstanceState(state)
        state.putLong(STATE_POSITION, player.currentPosition)
    }

    override fun onDestroy() {
        view.player = null
        player.release()
        super.onDestroy()
    }

    companion object {
        const val EXTRA_KEY = "key"
        const val EXTRA_TITLE = "title"
        const val EXTRA_NAME = "name"
        private const val STATE_POSITION = "position"
        private const val JUMP = 10_000L
    }
}
