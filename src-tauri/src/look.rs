//! Вид окна Android снаружи страницы. Рисует `Look.kt`.

use anyhow::Result;
use jni::JNIEnv;
use jni::objects::{JClass, JValue};

use crate::java::Bridge;

static JAVA: Bridge = Bridge::new("вид окна");

/// `color` — цвет страницы у краёв, `0xAARRGGBB`.
pub async fn set(light: bool, color: u32) -> Result<()> {
    JAVA.call(move |env, class| {
        let args = [light.into(), JValue::Int(color as i32)];
        env.call_static_method(class, "set", "(ZI)V", &args)?.v()
    })
    .await
}

/// Видео на весь экран: без полос системы, широкое — поперёк телефона.
pub async fn fullscreen(on: bool, wide: bool) -> Result<()> {
    JAVA.call(move |env, class| {
        env.call_static_method(class, "fullscreen", "(ZZ)V", &[on.into(), wide.into()])?.v()
    })
    .await
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Look_nativeInit(env: JNIEnv, class: JClass) {
    JAVA.init(&env, class);
}
