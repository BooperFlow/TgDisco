//! Команды интерфейса: люди, группы, стикеры, голосовые сообщения и свой аккаунт.

use tauri::ipc::Request;
use tgd_shared::{
    AccountNotifications, Audience, AuthState, CustomEmoji, Devices, GroupInfo, GroupMember,
    GroupPermissions, Message, OwnProfile, PrivacyPeople, PrivacyRule, PrivacyTopic, Profile,
    ScopeRules, Security, SecurityChange, Sticker, StickerSet, User,
};

use crate::commands::{Answer, Shared, blocking, body, header, text};

#[tauri::command]
pub async fn profile(core: Shared<'_>, user_id: i64) -> Answer<Profile> {
    core.telegram().map_err(text)?.profile(user_id).await.map_err(text)
}

#[tauri::command]
pub async fn set_blocked(core: Shared<'_>, user_id: i64, blocked: bool) -> Answer<()> {
    core.telegram().map_err(text)?.set_blocked(user_id, blocked).await.map_err(text)
}

#[tauri::command]
pub async fn blocked_people(core: Shared<'_>) -> Answer<Vec<User>> {
    core.telegram().map_err(text)?.blocked_people().await.map_err(text)
}

#[tauri::command]
pub async fn own_profile(core: Shared<'_>) -> Answer<OwnProfile> {
    core.telegram().map_err(text)?.own_profile().await.map_err(text)
}

#[tauri::command]
pub async fn update_own_profile(core: Shared<'_>, profile: OwnProfile) -> Answer<()> {
    let telegram = core.telegram().map_err(text)?;
    let me = telegram.update_own_profile(&profile).await.map_err(text)?;
    core.set_auth(AuthState::Ready { me });
    Ok(())
}

#[tauri::command]
pub async fn account_devices(core: Shared<'_>) -> Answer<Devices> {
    core.telegram().map_err(text)?.devices().await.map_err(text)
}

/// Без `id` завершает все сеансы, кроме этого.
#[tauri::command]
pub async fn end_session(core: Shared<'_>, id: Option<String>) -> Answer<()> {
    core.telegram().map_err(text)?.end_session(id.as_deref()).await.map_err(text)
}

#[tauri::command]
pub async fn privacy(core: Shared<'_>) -> Answer<Vec<PrivacyRule>> {
    core.telegram().map_err(text)?.privacy().await.map_err(text)
}

#[tauri::command]
pub async fn set_privacy(core: Shared<'_>, topic: PrivacyTopic, audience: Audience) -> Answer<()> {
    core.telegram().map_err(text)?.set_privacy(topic, audience).await.map_err(text)
}

#[tauri::command]
pub async fn privacy_people(core: Shared<'_>, topic: PrivacyTopic) -> Answer<PrivacyPeople> {
    core.telegram().map_err(text)?.privacy_people(topic).await.map_err(text)
}

#[tauri::command]
pub async fn set_privacy_people(
    core: Shared<'_>,
    topic: PrivacyTopic,
    allow: Vec<i64>,
    deny: Vec<i64>,
) -> Answer<()> {
    let telegram = core.telegram().map_err(text)?;
    telegram.set_privacy_people(topic, &allow, &deny).await.map_err(text)
}

#[tauri::command]
pub async fn security(core: Shared<'_>) -> Answer<Security> {
    core.telegram().map_err(text)?.security().await.map_err(text)
}

#[tauri::command]
pub async fn change_security(core: Shared<'_>, change: SecurityChange) -> Answer<()> {
    core.telegram().map_err(text)?.change_security(change).await.map_err(text)
}

/// Без `id` отключает все сайты.
#[tauri::command]
pub async fn disconnect_site(core: Shared<'_>, id: Option<String>) -> Answer<()> {
    core.telegram().map_err(text)?.disconnect_site(id.as_deref()).await.map_err(text)
}

#[tauri::command]
pub async fn set_own_photo(core: Shared<'_>, request: Request<'_>) -> Answer<()> {
    let name = header(&request, "x-name").unwrap_or_else(|| "photo.jpg".into());
    let data = body(&request)?;
    let me = core.telegram().map_err(text)?.set_own_photo(&name, data).await.map_err(text)?;
    core.set_auth(AuthState::Ready { me });
    Ok(())
}

#[tauri::command]
pub async fn remove_own_photo(core: Shared<'_>) -> Answer<()> {
    let me = core.telegram().map_err(text)?.remove_own_photo().await.map_err(text)?;
    core.set_auth(AuthState::Ready { me });
    Ok(())
}

// -------------------------------------------------------------------- уведомления аккаунта

#[tauri::command]
pub async fn account_notifications(core: Shared<'_>) -> Answer<AccountNotifications> {
    core.telegram().map_err(text)?.account_notifications().await.map_err(text)
}

#[tauri::command]
pub async fn set_notify_scope(core: Shared<'_>, rules: ScopeRules) -> Answer<()> {
    core.telegram().map_err(text)?.set_notify_scope(&rules).await.map_err(text)
}

#[tauri::command]
pub async fn forget_notify_exception(core: Shared<'_>, chat_id: i64) -> Answer<()> {
    core.telegram().map_err(text)?.forget_notify_exception(chat_id).await.map_err(text)
}

#[tauri::command]
pub async fn set_contact_joined(core: Shared<'_>, notify: bool) -> Answer<()> {
    core.telegram().map_err(text)?.set_contact_joined(notify).await.map_err(text)
}

#[tauri::command]
pub async fn reset_notifications(core: Shared<'_>) -> Answer<()> {
    core.telegram().map_err(text)?.reset_notifications().await.map_err(text)
}

// -------------------------------------------------------------------- группы

#[tauri::command]
pub async fn group(core: Shared<'_>, id: i64) -> Answer<GroupInfo> {
    core.telegram().map_err(text)?.group(id).await.map_err(text)
}

#[tauri::command]
pub async fn group_members(core: Shared<'_>, id: i64) -> Answer<Vec<GroupMember>> {
    core.telegram().map_err(text)?.group_members(id).await.map_err(text)
}

#[tauri::command]
pub async fn rename_group(core: Shared<'_>, id: i64, title: String) -> Answer<()> {
    core.telegram().map_err(text)?.rename_group(id, &title).await.map_err(text)
}

#[tauri::command]
pub async fn describe_group(core: Shared<'_>, id: i64, about: String) -> Answer<()> {
    core.telegram().map_err(text)?.describe_group(id, &about).await.map_err(text)
}

#[tauri::command]
pub async fn set_group_photo(core: Shared<'_>, request: Request<'_>) -> Answer<()> {
    let id = header(&request, "x-chat").and_then(|v| v.parse().ok()).ok_or("Не указана группа")?;
    let name = header(&request, "x-name").unwrap_or_else(|| "photo.jpg".into());
    let data = body(&request)?;
    core.telegram().map_err(text)?.set_group_photo(id, &name, data).await.map_err(text)
}

#[tauri::command]
pub async fn set_group_permissions(
    core: Shared<'_>,
    id: i64,
    permissions: GroupPermissions,
) -> Answer<()> {
    let telegram = core.telegram().map_err(text)?;
    telegram.set_group_permissions(id, permissions).await.map_err(text)
}

#[tauri::command]
pub async fn set_slow_mode(core: Shared<'_>, id: i64, seconds: i32) -> Answer<()> {
    core.telegram().map_err(text)?.set_slow_mode(id, seconds).await.map_err(text)
}

#[tauri::command]
pub async fn set_forum(core: Shared<'_>, id: i64, enabled: bool) -> Answer<()> {
    core.telegram().map_err(text)?.set_forum(id, enabled).await.map_err(text)
}

#[tauri::command]
pub async fn remove_member(core: Shared<'_>, id: i64, user_id: i64, ban: bool) -> Answer<()> {
    core.telegram().map_err(text)?.remove_member(id, user_id, ban).await.map_err(text)
}

#[tauri::command]
pub async fn set_admin(core: Shared<'_>, id: i64, user_id: i64, admin: bool) -> Answer<()> {
    core.telegram().map_err(text)?.set_admin(id, user_id, admin).await.map_err(text)
}

#[tauri::command]
pub async fn set_archived(core: Shared<'_>, chat_id: i64, archived: bool) -> Answer<()> {
    core.telegram().map_err(text)?.set_archived(chat_id, archived).await.map_err(text)
}

// -------------------------------------------------------------------- стикеры и голосовые

#[tauri::command]
pub async fn sticker_sets(core: Shared<'_>) -> Answer<Vec<StickerSet>> {
    core.telegram().map_err(text)?.sticker_sets().await.map_err(text)
}

#[tauri::command]
pub async fn sticker_set(core: Shared<'_>, id: String) -> Answer<Vec<Sticker>> {
    core.telegram().map_err(text)?.sticker_set(&id).await.map_err(text)
}

#[tauri::command]
pub async fn custom_emoji(core: Shared<'_>, ids: Vec<String>) -> Answer<Vec<CustomEmoji>> {
    core.telegram().map_err(text)?.custom_emoji(&ids).await.map_err(text)
}

#[tauri::command]
pub async fn send_sticker(
    core: Shared<'_>,
    chat_id: i64,
    topic_id: Option<i32>,
    reply_to: Option<i32>,
    id: String,
) -> Answer<Message> {
    let telegram = core.telegram().map_err(text)?;
    telegram.send_sticker(chat_id, topic_id, reply_to, &id).await.map_err(text)
}

#[tauri::command]
pub async fn start_voice_note(core: Shared<'_>) -> Answer<()> {
    crate::voice::request_permission("microphone", "Без доступа к микрофону голосовое не записать")
        .await
        .map_err(text)?;
    core.voice.audio.start_note();
    Ok(())
}

#[tauri::command]
pub fn cancel_voice_note(core: Shared<'_>) {
    core.voice.audio.finish_note();
}

#[tauri::command]
pub async fn send_voice_note(
    core: Shared<'_>,
    chat_id: i64,
    topic_id: Option<i32>,
    reply_to: Option<i32>,
) -> Answer<Message> {
    let samples = core.voice.audio.finish_note().unwrap_or_default();
    // Короче трети секунды — это случайное нажатие.
    if samples.len() < tgd_audio::SAMPLE_RATE as usize / 3 {
        return Err("Запись слишком короткая".into());
    }
    let telegram = core.telegram().map_err(text)?;
    let note = blocking(move || tgd_audio::encode_voice_note(&samples)).await?;
    telegram
        .send_voice(chat_id, topic_id, reply_to, note.ogg, note.seconds, &note.waveform)
        .await
        .map_err(text)
}

#[tauri::command]
pub async fn mark_heard(core: Shared<'_>, chat_id: i64, id: i32) -> Answer<()> {
    core.telegram().map_err(text)?.mark_heard(chat_id, id).await.map_err(text)
}
