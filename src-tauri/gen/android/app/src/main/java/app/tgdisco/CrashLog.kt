package app.tgdisco

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import java.io.File

/**
 * Дописывает падения Kotlin и нативных библиотек в журнал, который ведёт `report.rs`.
 * Тексты исключений не сохраняем: в них может оказаться личное. Хватает типа и места.
 */
object CrashLog {
    private const val FRAMES = 14

    fun start(context: Context) {
        // Эту же папку Rust получает как app_data_dir.
        val journal = File(context.dataDir, "journal.log")
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            runCatching { journal.appendText(describe(error)) }
            previous?.uncaughtException(thread, error)
        }
        if (Build.VERSION.SDK_INT >= 30) runCatching { noteLastExit(context, journal) }
    }

    private fun describe(error: Throwable) = buildString {
        generateSequence(error) { it.cause }.take(4).forEach { cause ->
            appendLine("СБОЙ: ${cause.javaClass.name}")
            cause.stackTrace.take(FRAMES).forEach { appendLine("  at $it") }
        }
    }

    /** Падение внутри C++ Java не видит, но система помнит, чем закончился прошлый запуск. */
    @androidx.annotation.RequiresApi(30)
    private fun noteLastExit(context: Context, journal: File) {
        val manager = context.getSystemService(ActivityManager::class.java)
        // Рядом записаны и служебные процессы WebView: они завершаются следом за приложением.
        val last = manager.getHistoricalProcessExitReasons(null, 0, 10)
            .firstOrNull { it.processName == context.packageName } ?: return
        val seen = context.getSharedPreferences("crash", Context.MODE_PRIVATE)
        if (seen.getLong("last", 0) == last.timestamp) return
        seen.edit().putLong("last", last.timestamp).apply()
        val reason = when (last.reason) {
            ApplicationExitInfo.REASON_CRASH_NATIVE -> "нативный код, сигнал ${last.status}"
            ApplicationExitInfo.REASON_ANR -> "приложение не отвечало"
            else -> return
        }
        journal.appendText("СБОЙ: $reason\n")
    }
}
