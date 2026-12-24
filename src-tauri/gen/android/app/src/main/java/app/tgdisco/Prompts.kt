package app.tgdisco

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.core.content.ContextCompat
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

internal val mainThread = Handler(Looper.getMainLooper())

/** Вопросы к пользователю. Каждый ждёт ответа, поэтому вызывается не из главного потока. */
internal object Prompts {
    fun request(context: Context, kind: String): Boolean = when (kind) {
        "microphone" -> microphone(context)
        "camera" -> granted(context, Manifest.permission.CAMERA) ||
            ask(listOf(Manifest.permission.CAMERA))[Manifest.permission.CAMERA] == true
        "storage" -> Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q ||
            granted(context, Manifest.permission.WRITE_EXTERNAL_STORAGE) ||
            ask(listOf(Manifest.permission.WRITE_EXTERNAL_STORAGE))
                .values.any { it }
        "screen" -> screen(context)
        "overlay" -> overlay(context)
        "install" -> install(context)
        "notifications" -> Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            granted(context, Manifest.permission.POST_NOTIFICATIONS) ||
            ask(listOf(Manifest.permission.POST_NOTIFICATIONS)).values.any { it }
        else -> throw IllegalArgumentException("неизвестное разрешение $kind")
    }

    fun granted(context: Context, permission: String) =
        ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

    /** Уведомление о разговоре спрашивается заодно: отказ от него звонку не мешает. */
    private fun microphone(context: Context): Boolean {
        val wanted = buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                add(Manifest.permission.POST_NOTIFICATIONS)
            }
        }.filterNot { granted(context, it) }
        // Уведомления могли запретить навсегда — ради них одних не переспрашиваем.
        if (Manifest.permission.RECORD_AUDIO !in wanted) return true
        return ask(wanted)[Manifest.permission.RECORD_AUDIO] == true
    }

    private fun ask(names: List<String>): Map<String, Boolean> =
        fromActivity { activity, done -> activity.askPermissions(names) { done(it) } } ?: emptyMap()

    private fun screen(context: Context): Boolean {
        val manager = context.getSystemService(MediaProjectionManager::class.java)
        val consent = fromActivity<Intent?> { activity, done ->
            activity.askScreen(manager.createScreenCaptureIntent()) { code, data ->
                done(data.takeIf { code == Activity.RESULT_OK })
            }
        } ?: return false
        // Android 14+ разрешает захват только уже работающему сервису нужного вида.
        if (!CallService.allowProjection()) return false
        // Не вышло — сервис не должен остаться с правом на захват, которого нет.
        runCatching { ScreenShare.grant(context, consent) }
            .onFailure { CallService.projectionEnded() }
            .getOrThrow()
        return true
    }

    private fun overlay(context: Context): Boolean {
        if (Settings.canDrawOverlays(context)) return true
        openSettings(context, Settings.ACTION_MANAGE_OVERLAY_PERMISSION)
        return Settings.canDrawOverlays(context)
    }

    private fun install(context: Context): Boolean {
        if (context.packageManager.canRequestPackageInstalls()) return true
        openSettings(context, Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES)
        return context.packageManager.canRequestPackageInstalls()
    }

    /** Открывает системную страницу TgDisco и ждёт возвращения с неё. */
    fun openSettings(context: Context, action: String) {
        val page = Intent(action, Uri.parse("package:${context.packageName}"))
        fromActivity<Unit> { activity, done -> activity.askScreen(page) { _, _ -> done(Unit) } }
    }

    private fun <T> fromActivity(action: (MainActivity, (T) -> Unit) -> Unit): T? {
        check(Looper.myLooper() != Looper.getMainLooper())
        val answer = CompletableFuture<T>()
        mainThread.post {
            val activity = MainActivity.current?.get()
            if (activity == null) {
                answer.completeExceptionally(IllegalStateException("окно закрыто"))
            } else {
                runCatching { action(activity) { answer.complete(it) } }
                    .onFailure(answer::completeExceptionally)
            }
        }
        // Пять минут — чтобы забытый диалог не держал поток вечно.
        return runCatching { answer.get(5, TimeUnit.MINUTES) }.getOrNull()
    }
}
