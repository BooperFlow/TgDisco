//! Карточки людей и свой аккаунт: профиль, приватность, устройства.

use anyhow::{Context, Result, bail};
use grammers_tl_types as tl;
use tgd_shared::{
    Audience, Birthday, Device, Devices, OwnProfile, PrivacyRule, PrivacyTopic, Profile, Seen, User,
};

use crate::Telegram;

impl Telegram {
    pub(crate) async fn input_user(&self, id: i64) -> Result<tl::enums::InputUser> {
        if id == self.directory.me() {
            return Ok(tl::enums::InputUser::UserSelf);
        }
        match self.input_peer(id).await? {
            tl::enums::InputPeer::User(user) => {
                Ok(tl::types::InputUser { user_id: user.user_id, access_hash: user.access_hash }
                    .into())
            }
            tl::enums::InputPeer::PeerSelf => Ok(tl::enums::InputUser::UserSelf),
            _ => bail!("это не человек"),
        }
    }

    async fn full_user(&self, id: i64) -> Result<(tl::types::UserFull, tl::types::User)> {
        let request = tl::functions::users::GetFullUser { id: self.input_user(id).await? };
        let tl::enums::users::UserFull::Full(answer) = self.client.invoke(&request).await?;
        self.remember(&answer.users, &answer.chats).await;
        let tl::enums::UserFull::Full(full) = answer.full_user;
        let user = answer.users.into_iter().find_map(|user| match user {
            tl::enums::User::User(user) if user.id == full.id => Some(user),
            _ => None,
        });
        Ok((full, user.context("Аккаунт удалён")?))
    }

    pub async fn profile(&self, id: i64) -> Result<Profile> {
        let (full, user) = self.full_user(id).await?;
        self.rules.note(id, None, &full.notify_settings);
        Ok(Profile {
            user: self.directory.get(id),
            about: full.about.unwrap_or_default(),
            phone: user.phone.filter(|phone| !phone.is_empty()).map(|phone| format!("+{phone}")),
            seen: seen(user.status.as_ref()),
            common_groups: full.common_chats_count,
            contact: user.contact,
            blocked: full.blocked,
            muted: self.is_muted(id, None),
        })
    }

    pub async fn set_blocked(&self, id: i64, blocked: bool) -> Result<()> {
        let id = self.input_peer(id).await?;
        if blocked {
            let request = tl::functions::contacts::Block { my_stories_from: false, id };
            self.client.invoke(&request).await?;
        } else {
            let request = tl::functions::contacts::Unblock { my_stories_from: false, id };
            self.client.invoke(&request).await?;
        }
        Ok(())
    }

    pub async fn blocked_people(&self) -> Result<Vec<User>> {
        let request =
            tl::functions::contacts::GetBlocked { my_stories_from: false, offset: 0, limit: 100 };
        let (users, chats) = match self.client.invoke(&request).await? {
            tl::enums::contacts::Blocked::Blocked(b) => (b.users, b.chats),
            tl::enums::contacts::Blocked::Slice(b) => (b.users, b.chats),
        };
        self.remember(&users, &chats).await;
        Ok(users.iter().map(|user| self.directory.remember_user(user)).collect())
    }

    // ------------------------------------------------------------ свой аккаунт

    pub async fn own_profile(&self) -> Result<OwnProfile> {
        let (full, user) = self.full_user(self.directory.me()).await?;
        Ok(OwnProfile {
            first_name: user.first_name.unwrap_or_default(),
            last_name: user.last_name.unwrap_or_default(),
            about: full.about.unwrap_or_default(),
            username: user.username.unwrap_or_default(),
            phone: user.phone.map(|phone| format!("+{phone}")).unwrap_or_default(),
            birthday: full.birthday.map(|tl::enums::Birthday::Birthday(b)| Birthday {
                day: b.day,
                month: b.month,
                year: b.year,
            }),
        })
    }

    /// Меняет только то, что отличается от нынешнего.
    pub async fn update_own_profile(&self, new: &OwnProfile) -> Result<User> {
        let old = self.own_profile().await?;
        let changed = |old: &str, new: &str| (old != new.trim()).then(|| new.trim().to_owned());
        if new.first_name.trim().is_empty() {
            bail!("Имя не может быть пустым");
        }
        let request = tl::functions::account::UpdateProfile {
            first_name: changed(&old.first_name, &new.first_name),
            last_name: changed(&old.last_name, &new.last_name),
            about: changed(&old.about, &new.about),
        };
        if request.first_name.is_some() || request.last_name.is_some() || request.about.is_some() {
            let user = self.client.invoke(&request).await?;
            self.remember(&[user], &[]).await;
        }
        let username = new.username.trim().trim_start_matches('@');
        if username != old.username {
            let request = tl::functions::account::UpdateUsername { username: username.to_owned() };
            let user = self.client.invoke(&request).await?;
            self.remember(&[user], &[]).await;
        }
        if new.birthday != old.birthday {
            self.set_birthday(new.birthday).await?;
        }
        Ok(self.directory.get(self.directory.me()))
    }

    pub async fn devices(&self) -> Result<Devices> {
        let request = tl::functions::account::GetAuthorizations {};
        let tl::enums::account::Authorizations::Authorizations(answer) =
            self.client.invoke(&request).await?;
        let mut devices: Vec<Device> = answer
            .authorizations
            .into_iter()
            .map(|tl::enums::Authorization::Authorization(a)| Device {
                id: a.hash.to_string(),
                app: format!("{} {}", a.app_name, a.app_version),
                device: match a.system_version.is_empty() {
                    true => a.device_model,
                    false => format!("{}, {} {}", a.device_model, a.platform, a.system_version),
                },
                place: match a.country.is_empty() {
                    true => a.ip,
                    false => format!("{}, {}", a.ip, a.country),
                },
                active: a.date_active.into(),
                current: a.current,
            })
            .collect();
        devices.sort_by_key(|device| (!device.current, -device.active));
        Ok(Devices { list: devices, ttl_days: answer.authorization_ttl_days })
    }

    /// Завершает сеанс на другом устройстве; `None` — на всех, кроме этого.
    pub async fn end_session(&self, id: Option<&str>) -> Result<()> {
        match id {
            Some(id) => {
                let hash = id.parse().context("неверный номер сеанса")?;
                self.client.invoke(&tl::functions::account::ResetAuthorization { hash }).await?;
            }
            None => {
                self.client.invoke(&tl::functions::auth::ResetAuthorizations {}).await?;
            }
        }
        Ok(())
    }

    pub async fn privacy(&self) -> Result<Vec<PrivacyRule>> {
        let mut rules = Vec::new();
        for topic in PrivacyTopic::ALL {
            let raw = self.raw_privacy(topic).await?;
            rules.push(PrivacyRule {
                topic,
                audience: audience(&raw),
                exceptions: raw.iter().map(exceptions).sum(),
            });
        }
        Ok(rules)
    }

    pub(crate) async fn raw_privacy(
        &self,
        topic: PrivacyTopic,
    ) -> Result<Vec<tl::enums::PrivacyRule>> {
        let request = tl::functions::account::GetPrivacy { key: privacy_key(topic) };
        let tl::enums::account::PrivacyRules::Rules(answer) = self.client.invoke(&request).await?;
        self.remember(&answer.users, &answer.chats).await;
        Ok(answer.rules)
    }

    /// Меняет общее правило, а исключения, заданные в Telegram, оставляет.
    pub async fn set_privacy(&self, topic: PrivacyTopic, audience: Audience) -> Result<()> {
        let mut rules = Vec::new();
        for rule in self.raw_privacy(topic).await? {
            rules.extend(self.kept_rule(rule).await?);
        }
        rules.extend(common_rules(audience));
        self.save_privacy(topic, rules).await
    }

    /// Меняет людей-исключения, а общее правило и группы-исключения оставляет.
    pub async fn set_privacy_people(
        &self,
        topic: PrivacyTopic,
        allow: &[i64],
        deny: &[i64],
    ) -> Result<()> {
        use tl::enums::PrivacyRule as P;
        let old = self.raw_privacy(topic).await?;
        let mut rules = Vec::new();
        if !allow.is_empty() {
            let users = self.input_users(allow).await?;
            rules.push(tl::types::InputPrivacyValueAllowUsers { users }.into());
        }
        if !deny.is_empty() {
            let users = self.input_users(deny).await?;
            rules.push(tl::types::InputPrivacyValueDisallowUsers { users }.into());
        }
        let audience = audience(&old);
        for rule in old {
            if !matches!(rule, P::PrivacyValueAllowUsers(_) | P::PrivacyValueDisallowUsers(_)) {
                rules.extend(self.kept_rule(rule).await?);
            }
        }
        rules.extend(common_rules(audience));
        self.save_privacy(topic, rules).await
    }

    async fn save_privacy(
        &self,
        topic: PrivacyTopic,
        rules: Vec<tl::enums::InputPrivacyRule>,
    ) -> Result<()> {
        self.client
            .invoke(&tl::functions::account::SetPrivacy { key: privacy_key(topic), rules })
            .await?;
        Ok(())
    }

    /// Правило-исключение в том виде, в каком его принимает Telegram; для общих — `None`.
    async fn kept_rule(
        &self,
        rule: tl::enums::PrivacyRule,
    ) -> Result<Option<tl::enums::InputPrivacyRule>> {
        use tl::enums::{InputPrivacyRule as I, PrivacyRule as P};
        Ok(Some(match rule {
            P::PrivacyValueAllowUsers(list) => {
                let users = self.input_users(&list.users).await?;
                tl::types::InputPrivacyValueAllowUsers { users }.into()
            }
            P::PrivacyValueDisallowUsers(list) => {
                let users = self.input_users(&list.users).await?;
                tl::types::InputPrivacyValueDisallowUsers { users }.into()
            }
            P::PrivacyValueAllowChatParticipants(list) => {
                tl::types::InputPrivacyValueAllowChatParticipants { chats: list.chats }.into()
            }
            P::PrivacyValueDisallowChatParticipants(list) => {
                tl::types::InputPrivacyValueDisallowChatParticipants { chats: list.chats }.into()
            }
            P::PrivacyValueAllowCloseFriends => I::InputPrivacyValueAllowCloseFriends,
            P::PrivacyValueAllowPremium => I::InputPrivacyValueAllowPremium,
            P::PrivacyValueAllowBots => I::InputPrivacyValueAllowBots,
            P::PrivacyValueDisallowBots => I::InputPrivacyValueDisallowBots,
            P::PrivacyValueAllowContacts
            | P::PrivacyValueAllowAll
            | P::PrivacyValueDisallowContacts
            | P::PrivacyValueDisallowAll => return Ok(None),
        }))
    }

    async fn input_users(&self, ids: &[i64]) -> Result<Vec<tl::enums::InputUser>> {
        let mut users = Vec::with_capacity(ids.len());
        for id in ids {
            users.push(self.input_user(*id).await?);
        }
        Ok(users)
    }
}

fn common_rules(audience: Audience) -> Vec<tl::enums::InputPrivacyRule> {
    use tl::enums::InputPrivacyRule as I;
    match audience {
        Audience::Everyone => vec![I::InputPrivacyValueAllowAll],
        Audience::Contacts => {
            vec![I::InputPrivacyValueAllowContacts, I::InputPrivacyValueDisallowAll]
        }
        Audience::Nobody => vec![I::InputPrivacyValueDisallowAll],
    }
}

fn privacy_key(topic: PrivacyTopic) -> tl::enums::InputPrivacyKey {
    use tl::enums::InputPrivacyKey as K;
    match topic {
        PrivacyTopic::Phone => K::PhoneNumber,
        PrivacyTopic::LastSeen => K::StatusTimestamp,
        PrivacyTopic::Photo => K::ProfilePhoto,
        PrivacyTopic::About => K::About,
        PrivacyTopic::Forwards => K::Forwards,
        PrivacyTopic::Calls => K::PhoneCall,
        PrivacyTopic::DirectCalls => K::PhoneP2P,
        PrivacyTopic::Groups => K::ChatInvite,
        PrivacyTopic::Voice => K::VoiceMessages,
        PrivacyTopic::Birthday => K::Birthday,
        PrivacyTopic::FindByPhone => K::AddedByPhone,
    }
}

fn audience(rules: &[tl::enums::PrivacyRule]) -> Audience {
    use tl::enums::PrivacyRule as P;
    if rules.iter().any(|rule| matches!(rule, P::PrivacyValueAllowAll)) {
        Audience::Everyone
    } else if rules.iter().any(|rule| matches!(rule, P::PrivacyValueAllowContacts)) {
        Audience::Contacts
    } else {
        Audience::Nobody
    }
}

fn exceptions(rule: &tl::enums::PrivacyRule) -> usize {
    use tl::enums::PrivacyRule as P;
    match rule {
        P::PrivacyValueAllowUsers(list) => list.users.len(),
        P::PrivacyValueDisallowUsers(list) => list.users.len(),
        P::PrivacyValueAllowChatParticipants(list) => list.chats.len(),
        P::PrivacyValueDisallowChatParticipants(list) => list.chats.len(),
        _ => 0,
    }
}

fn seen(status: Option<&tl::enums::UserStatus>) -> Seen {
    use tl::enums::UserStatus as S;
    match status {
        Some(S::Online(_)) => Seen::Online,
        Some(S::Offline(status)) => Seen::At(status.was_online.into()),
        Some(S::Recently(_)) => Seen::Recently,
        Some(S::LastWeek(_)) => Seen::Week,
        Some(S::LastMonth(_)) => Seen::Month,
        Some(S::Empty) | None => Seen::Hidden,
    }
}

#[cfg(test)]
mod tests {
    use tl::enums::PrivacyRule as P;

    use super::*;

    #[test]
    fn privacy_reads_like_in_telegram() {
        let friends =
            || P::PrivacyValueAllowUsers(tl::types::PrivacyValueAllowUsers { users: vec![1, 2] });
        assert_eq!(audience(&[friends(), P::PrivacyValueAllowAll]), Audience::Everyone);
        let contacts = [P::PrivacyValueAllowContacts, P::PrivacyValueDisallowAll];
        assert_eq!(audience(&contacts), Audience::Contacts);
        let nobody = [friends(), P::PrivacyValueDisallowAll];
        assert_eq!(audience(&nobody), Audience::Nobody);
        assert_eq!(nobody.iter().map(exceptions).sum::<usize>(), 2);
    }
}
