use serde::{Deserialize, Serialize};

use crate::AppEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Permission {
    #[serde(rename = "messages.read")]
    MessagesRead,
    #[serde(rename = "messages.send")]
    MessagesSend,
    #[serde(rename = "voice.read")]
    VoiceRead,
    #[serde(rename = "voice.control")]
    VoiceControl,
}

impl Permission {
    /// Чем это грозит — показывается перед включением.
    pub fn description(self) -> &'static str {
        match self {
            Self::MessagesRead => "Читать новые сообщения во всех чатах",
            Self::MessagesSend => "Отправлять сообщения от вашего имени",
            Self::VoiceRead => "Видеть, кто в голосовом канале и кто говорит",
            Self::VoiceControl => "Управлять микрофоном, звуком и пресетами",
        }
    }
}

/// Содержимое `plugin.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Строчные латинские буквы, цифры и дефис; совпадает с именем папки.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// Хосты, к которым плагину можно обращаться по HTTPS.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Скрипт; у чистой темы его нет.
    #[serde(default)]
    pub main: Option<String>,
    /// CSS, который применяется ко всему приложению.
    #[serde(default)]
    pub style: Option<String>,
    /// Показывать ли собственную панель плагина.
    #[serde(default)]
    pub panel: bool,
}

/// Что пользователь разрешил, когда включал плагин.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginGrant {
    pub permissions: Vec<Permission>,
    pub hosts: Vec<String>,
}

impl PluginGrant {
    pub fn for_manifest(manifest: &PluginManifest) -> Self {
        Self { permissions: manifest.permissions.clone(), hosts: manifest.hosts.clone() }
    }

    /// Хватает ли разрешённого. Обновление, попросившее больше, надо одобрить заново.
    pub fn covers(&self, manifest: &PluginManifest) -> bool {
        manifest.permissions.iter().all(|p| self.permissions.contains(p))
            && manifest.hosts.iter().all(|h| self.hosts.contains(h))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub manifest: PluginManifest,
    pub enabled: bool,
    /// Был включён, но новая версия просит больше прав.
    pub needs_approval: bool,
    /// CSS темы; заполнен только у включённых плагинов.
    pub style: Option<String>,
}

/// Событие, которое увидит плагин с данными правами.
pub fn plugin_event<'a>(
    event: &'a AppEvent,
    permissions: &[Permission],
) -> Option<PluginEvent<'a>> {
    let (needed, event) = match event {
        AppEvent::NewMessage(m) => (Permission::MessagesRead, PluginEvent::Message(m)),
        AppEvent::MessageEdited(m) => (Permission::MessagesRead, PluginEvent::Edited(m)),
        AppEvent::Voice(v) => (Permission::VoiceRead, PluginEvent::Voice(v)),
        AppEvent::Speaking(ids) => (Permission::VoiceRead, PluginEvent::Speaking(ids)),
        _ => return None,
    };
    permissions.contains(&needed).then_some(event)
}

#[derive(Debug, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum PluginEvent<'a> {
    Message(&'a crate::Message),
    Edited(&'a crate::Message),
    Voice(&'a crate::VoiceState),
    Speaking(&'a [i64]),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(json: &str) -> PluginManifest {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn manifest_defaults_to_no_rights() {
        let m = manifest(r#"{"id":"a","name":"A","version":"1"}"#);
        assert!(m.permissions.is_empty() && m.hosts.is_empty() && m.main.is_none() && !m.panel);
        assert!(
            serde_json::from_str::<PluginManifest>(
                r#"{"id":"a","name":"A","version":"1","permissions":["root"]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn new_rights_require_new_approval() {
        let old = manifest(
            r#"{"id":"a","name":"A","version":"1","permissions":["voice.read"],"hosts":["a.com"]}"#,
        );
        let grant = PluginGrant::for_manifest(&old);
        assert!(grant.covers(&old));
        let mut greedy = old.clone();
        greedy.permissions.push(Permission::MessagesRead);
        assert!(!grant.covers(&greedy));
        let mut talkative = old;
        talkative.hosts.push("evil.com".into());
        assert!(!grant.covers(&talkative));
    }

    #[test]
    fn events_are_filtered_by_permission() {
        let speaking = AppEvent::Speaking(vec![1]);
        assert!(plugin_event(&speaking, &[Permission::MessagesRead]).is_none());
        let seen = plugin_event(&speaking, &[Permission::VoiceRead]).unwrap();
        assert_eq!(serde_json::to_string(&seen).unwrap(), r#"{"event":"speaking","data":[1]}"#);
        let private = AppEvent::Auth(crate::AuthState::NeedPhone);
        assert!(
            plugin_event(&private, &[Permission::MessagesRead, Permission::VoiceRead]).is_none()
        );
    }
}
