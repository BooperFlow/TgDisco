//! Вызовы бэкенда и JS-прослойки.

use serde::de::DeserializeOwned;
use serde_json::Value;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/js/glue.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = invoke)]
    async fn js_invoke(command: &str, args: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = invokeBytes)]
    async fn js_invoke_bytes(
        command: &str,
        bytes: js_sys::Uint8Array,
        headers: &str,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = listen)]
    fn js_listen(name: &str, handler: &Closure<dyn FnMut(String)>) -> js_sys::Promise;
    #[wasm_bindgen(catch, js_name = mediaUrl)]
    async fn js_media_url(key: &str, mime: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = pickFile)]
    async fn js_pick_file(accept: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = transferredFile)]
    async fn js_transferred_file(transfer: JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = runCommand)]
    async fn js_run_command(
        plugin: &str,
        name: &str,
        args: &str,
        chat: &str,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = playVideo)]
    pub fn play_video(canvas: &web_sys::HtmlCanvasElement, key: &str) -> js_sys::Function;
    #[wasm_bindgen(js_name = showSticker)]
    fn js_show_sticker(
        host: &web_sys::Element,
        key: &str,
        mime: &str,
        on_fail: &JsValue,
    ) -> js_sys::Function;
    #[wasm_bindgen(js_name = whenVisible)]
    fn js_when_visible(element: &web_sys::Element, then: &JsValue);
    /// Узкое окно: список и чат показываются по очереди.
    pub fn narrow() -> bool;
    pub fn focused() -> bool;
    #[wasm_bindgen(js_name = windowLabel)]
    pub fn window_label() -> String;
    #[wasm_bindgen(js_name = openUrl)]
    pub fn open_url(url: &str);
    #[wasm_bindgen(js_name = copyText)]
    pub fn copy_text(text: &str) -> js_sys::Promise;
    #[wasm_bindgen(js_name = syncPlugins)]
    pub fn sync_plugins(list: &str, on_command: &Closure<dyn FnMut(String, String, String)>);
    #[wasm_bindgen(js_name = pluginEvent)]
    pub fn plugin_event(id: &str, event: &str);
    #[wasm_bindgen(js_name = showPlugin)]
    pub fn show_plugin(id: Option<String>);
    #[wasm_bindgen(js_name = applyThemes)]
    pub fn apply_themes(css: &str);
}

fn message(error: JsValue) -> String {
    error
        .as_string()
        .or_else(|| js_sys::Reflect::get(&error, &"message".into()).ok()?.as_string())
        .unwrap_or_else(|| format!("{error:?}"))
}

fn parse<T: DeserializeOwned>(answer: Result<JsValue, JsValue>) -> Result<T, String> {
    let text = answer.map_err(message)?.as_string().unwrap_or_default();
    serde_json::from_str(&text).map_err(|error| format!("неожиданный ответ: {error}"))
}

pub async fn call<T: DeserializeOwned>(command: &str, args: Value) -> Result<T, String> {
    parse(js_invoke(command, &args.to_string()).await)
}

pub async fn call_bytes<T: DeserializeOwned>(
    command: &str,
    bytes: js_sys::Uint8Array,
    headers: Value,
) -> Result<T, String> {
    parse(js_invoke_bytes(command, bytes, &headers.to_string()).await)
}

/// Подписка живёт до закрытия окна.
pub fn listen(name: &str, handler: impl FnMut(String) + 'static) {
    let closure = Closure::new(handler);
    let _ = js_listen(name, &closure);
    closure.forget();
}

pub async fn media_url(key: &str, mime: &str) -> Result<String, String> {
    js_media_url(key, mime).await.map_err(message)?.as_string().ok_or_else(|| "нет данных".into())
}

/// Показывает стикер и возвращает функцию, которая его убирает.
pub fn show_sticker(
    host: &web_sys::Element,
    key: &str,
    mime: &str,
    on_fail: impl FnOnce() + 'static,
) -> js_sys::Function {
    js_show_sticker(host, key, mime, &Closure::once_into_js(on_fail))
}

/// Зовёт один раз, когда элемент почти на экране.
pub fn when_visible(element: &web_sys::Element, then: impl FnOnce() + 'static) {
    js_when_visible(element, &Closure::once_into_js(then));
}

pub struct PickedFile {
    pub name: String,
    pub data: js_sys::Uint8Array,
}

impl PickedFile {
    fn from_js(value: JsValue) -> Option<Self> {
        let field = |name: &str| js_sys::Reflect::get(&value, &name.into()).ok();
        Some(Self { name: field("name")?.as_string()?, data: field("data")?.dyn_into().ok()? })
    }
}

pub async fn pick_file(accept: &str) -> Result<Option<PickedFile>, String> {
    Ok(PickedFile::from_js(js_pick_file(accept).await.map_err(message)?))
}

pub async fn transferred_file(transfer: JsValue) -> Option<PickedFile> {
    PickedFile::from_js(js_transferred_file(transfer).await.ok()?)
}

pub async fn run_command(
    plugin: &str,
    name: &str,
    args: &str,
    chat: &Value,
) -> Result<Option<String>, String> {
    let text = js_run_command(plugin, name, args, &chat.to_string()).await.map_err(message)?;
    Ok(text.as_string())
}
