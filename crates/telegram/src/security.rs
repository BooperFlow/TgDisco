//! Защита аккаунта: облачный пароль, сроки хранения, сайты, исключения приватности, фото.

use std::io::Cursor;

use anyhow::{Context, Result};
use grammers_tl_types as tl;
use tgd_shared::{Birthday, PrivacyPeople, PrivacyTopic, Security, SecurityChange, Site, User};

use crate::Telegram;

impl Telegram {
    pub async fn security(&self) -> Result<Security> {
        use tl::functions::{account, messages};
        let password = self.client.invoke(&account::GetPassword {});
        let history = self.client.invoke(&messages::GetDefaultHistoryTtl {});
        let life = self.client.invoke(&account::GetAccountTtl {});
        let content = self.client.invoke(&account::GetContentSettings {});
        let global = self.client.invoke(&account::GetGlobalPrivacySettings {});
        let sites = self.client.invoke(&account::GetWebAuthorizations {});
        let (password, history, life, content, global, sites) =
            tokio::try_join!(password, history, life, content, global, sites)?;
        let tl::enums::account::Password::Password(password) = password;
        let tl::enums::DefaultHistoryTtl::Ttl(history) = history;
        let tl::enums::AccountDaysTtl::Ttl(life) = life;
        let tl::enums::account::ContentSettings::Settings(content) = content;
        let tl::enums::GlobalPrivacySettings::Settings(global) = global;
        let tl::enums::account::WebAuthorizations::Authorizations(sites) = sites;
        let site = |tl::enums::WebAuthorization::Authorization(site)| Site {
            id: site.hash.to_string(),
            domain: site.domain,
            browser: join(&[&site.browser, &site.platform]),
            place: join(&[&site.ip, &site.region]),
            active: site.date_active.into(),
        };
        Ok(Security {
            password: password.has_password,
            hint: password.hint.filter(|hint| !hint.is_empty()),
            recovery: password.has_recovery,
            history_ttl: history.period,
            account_ttl: life.days,
            sensitive: content.sensitive_enabled,
            sensitive_can_change: content.sensitive_can_change,
            archive_strangers: global.archive_and_mute_new_noncontact_peers,
            keep_archived: global.keep_archived_unmuted,
            sites: sites.authorizations.into_iter().map(site).collect(),
        })
    }

    pub async fn change_security(&self, change: SecurityChange) -> Result<()> {
        use tl::functions::{account, messages};
        match change {
            SecurityChange::HistoryTtl(period) => {
                self.client.invoke(&messages::SetDefaultHistoryTtl { period }).await?;
            }
            SecurityChange::AccountTtl(days) => {
                let ttl = tl::types::AccountDaysTtl { days }.into();
                self.client.invoke(&account::SetAccountTtl { ttl }).await?;
            }
            SecurityChange::SessionTtl(authorization_ttl_days) => {
                let request = account::SetAuthorizationTtl { authorization_ttl_days };
                self.client.invoke(&request).await?;
            }
            SecurityChange::Sensitive(sensitive_enabled) => {
                self.client.invoke(&account::SetContentSettings { sensitive_enabled }).await?;
            }
            SecurityChange::ArchiveStrangers(on) => {
                self.change_global(|s| s.archive_and_mute_new_noncontact_peers = on).await?;
            }
            SecurityChange::KeepArchived(on) => {
                self.change_global(|s| s.keep_archived_unmuted = on).await?;
            }
        }
        Ok(())
    }

    /// Telegram принимает эти настройки только все разом.
    async fn change_global(
        &self,
        edit: impl FnOnce(&mut tl::types::GlobalPrivacySettings),
    ) -> Result<()> {
        let request = tl::functions::account::GetGlobalPrivacySettings {};
        let tl::enums::GlobalPrivacySettings::Settings(mut settings) =
            self.client.invoke(&request).await?;
        edit(&mut settings);
        let request =
            tl::functions::account::SetGlobalPrivacySettings { settings: settings.into() };
        self.client.invoke(&request).await?;
        Ok(())
    }

    /// Отключает сайт; `None` — все.
    pub async fn disconnect_site(&self, id: Option<&str>) -> Result<()> {
        use tl::functions::account;
        match id {
            Some(id) => {
                let hash = id.parse().context("неверный номер сайта")?;
                self.client.invoke(&account::ResetWebAuthorization { hash }).await?;
            }
            None => {
                self.client.invoke(&account::ResetWebAuthorizations {}).await?;
            }
        }
        Ok(())
    }

    pub async fn privacy_people(&self, topic: PrivacyTopic) -> Result<PrivacyPeople> {
        use tl::enums::PrivacyRule as P;
        let mut people = PrivacyPeople::default();
        for rule in self.raw_privacy(topic).await? {
            let (list, ids) = match rule {
                P::PrivacyValueAllowUsers(rule) => (&mut people.allow, rule.users),
                P::PrivacyValueDisallowUsers(rule) => (&mut people.deny, rule.users),
                _ => continue,
            };
            list.extend(ids.into_iter().map(|id| self.directory.get(id)));
        }
        Ok(people)
    }

    pub async fn set_own_photo(&self, name: &str, data: Vec<u8>) -> Result<User> {
        let size = data.len();
        let file = self.client.upload_stream(&mut Cursor::new(data), size, name.to_owned()).await?;
        let request = tl::functions::photos::UploadProfilePhoto {
            fallback: false,
            bot: None,
            file: Some(file.raw),
            video: None,
            video_start_ts: None,
            video_emoji_markup: None,
        };
        let tl::enums::photos::Photo::Photo(answer) = self.client.invoke(&request).await?;
        self.remember(&answer.users, &[]).await;
        Ok(self.directory.get(self.directory.me()))
    }

    /// Убирает нынешнее фото; Telegram покажет предыдущее, если оно было.
    pub async fn remove_own_photo(&self) -> Result<User> {
        let request = tl::functions::photos::UpdateProfilePhoto {
            fallback: false,
            bot: None,
            id: tl::enums::InputPhoto::Empty,
        };
        let tl::enums::photos::Photo::Photo(answer) = self.client.invoke(&request).await?;
        self.remember(&answer.users, &[]).await;
        Ok(self.directory.get(self.directory.me()))
    }

    pub(crate) async fn set_birthday(&self, birthday: Option<Birthday>) -> Result<()> {
        let birthday = birthday
            .map(|b| tl::types::Birthday { day: b.day, month: b.month, year: b.year }.into());
        self.client.invoke(&tl::functions::account::UpdateBirthday { birthday }).await?;
        Ok(())
    }
}

fn join(parts: &[&str]) -> String {
    parts.iter().copied().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ")
}
