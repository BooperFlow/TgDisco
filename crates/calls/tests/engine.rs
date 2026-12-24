//! Проверяет настоящий NTgCalls без сети: звонок создаётся, источники включаются, кадры принимаются.
#![cfg(not(target_os = "android"))]

use tgd_calls::{AudioTrack, CallEngine, Capture};

#[tokio::test(flavor = "multi_thread")]
async fn creates_group_call_and_accepts_audio() {
    let engine = CallEngine::new(Box::new(|_| {})).unwrap();
    let chat = -1001;
    let params = engine.create(chat).await.unwrap();
    let json: serde_json::Value = serde_json::from_str(&params).unwrap();
    for field in ["ufrag", "pwd", "fingerprints", "ssrc"] {
        assert!(json.get(field).is_some(), "нет {field} в {params}");
    }

    let capture = Capture { system_audio: true, ..Default::default() };
    engine.set_capture(chat, &capture).await.unwrap();
    engine.enable_playback(chat).await.unwrap();
    engine.send_audio(chat, AudioTrack::Microphone, &[0; 480]).await.unwrap();
    engine.send_audio(chat, AudioTrack::System, &[0; 960]).await.unwrap();
    engine.set_muted(chat, true).await.unwrap();
    // Настоящий режим известен только после подключения; здесь важно, что запрос проходит.
    engine.mode(chat).await.unwrap();
    engine.stop(chat).await.unwrap();
    engine.stop(chat).await.expect("повторная остановка безвредна");
    let late = engine.send_audio(chat, AudioTrack::Microphone, &[0; 480]).await;
    assert!(late.is_err(), "после остановки звук некуда слать");
}
