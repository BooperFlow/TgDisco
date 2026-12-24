package app.tgdisco

import android.app.Application

class TgDiscoApp : Application() {
    override fun onCreate() {
        super.onCreate()
        CrashLog.start(this)
        // Rust обращается к мостам сразу после старта, поэтому они готовы раньше Activity.
        System.loadLibrary("tgdisco_lib")
        CallBridge.start(this)
        AudioBridge.start(this)
        Look.start()
        PlayerBridge.start(this)
        Notifier.start(this)
    }
}
