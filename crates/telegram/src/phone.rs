//! Личные звонки: вызов, обмен ключами и служебные данные соединения.
//!
//! Порядок шагов описан в <https://core.telegram.org/api/end-to-end/video-calls>. Звонящий
//! сначала присылает только отпечаток своей половины ключа, а саму половину — после ответа:
//! так подменить ключ по дороге незаметно нельзя.

use anyhow::{Context, Result, bail};
use grammers_tl_types as tl;
use tgd_shared::{KeyNumbers, PhoneProtocol, PhoneRoute, PhoneServer, User};

use crate::updates::CallSignal;
use crate::{Telegram, random_id};

#[derive(Debug, Clone, PartialEq)]
pub struct PhoneHandle {
    pub id: i64,
    access_hash: i64,
}

impl PhoneHandle {
    fn input(&self) -> tl::enums::InputPhoneCall {
        tl::types::InputPhoneCall { id: self.id, access_hash: self.access_hash }.into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HangUp {
    /// Положили трубку.
    Ended,
    /// Не дождались ответа.
    Missed,
    /// Отклонили.
    Busy,
    /// Связь пропала.
    Lost,
}

impl HangUp {
    fn raw(self) -> tl::enums::PhoneCallDiscardReason {
        use tl::enums::PhoneCallDiscardReason as R;
        match self {
            Self::Ended => R::Hangup,
            Self::Missed => R::Missed,
            Self::Busy => R::Busy,
            Self::Lost => R::Disconnect,
        }
    }

    fn from_raw(raw: Option<&tl::enums::PhoneCallDiscardReason>) -> Self {
        use tl::enums::PhoneCallDiscardReason as R;
        match raw {
            Some(R::Missed) => Self::Missed,
            Some(R::Busy) => Self::Busy,
            Some(R::Disconnect) => Self::Lost,
            _ => Self::Ended,
        }
    }
}

#[derive(Debug)]
pub enum PhoneSignal {
    Incoming {
        call: PhoneHandle,
        user: User,
        video: bool,
        key_hash: Vec<u8>,
    },
    /// Вызов дошёл до устройства собеседника.
    Ringing {
        id: i64,
    },
    /// Собеседник ответил и прислал свою половину ключа.
    Accepted {
        id: i64,
        key: Vec<u8>,
    },
    Ready {
        id: i64,
        key: Vec<u8>,
        fingerprint: i64,
        route: PhoneRoute,
    },
    /// Служебные данные соединения, уже зашифрованные.
    Data {
        id: i64,
        data: Vec<u8>,
    },
    Ended {
        id: i64,
        reason: HangUp,
    },
}

fn protocol(ours: &PhoneProtocol) -> tl::enums::PhoneCallProtocol {
    tl::types::PhoneCallProtocol {
        udp_p2p: ours.udp_p2p,
        udp_reflector: ours.udp_reflector,
        min_layer: ours.min_layer,
        max_layer: ours.max_layer,
        library_versions: ours.versions.clone(),
    }
    .into()
}

fn route(call: &tl::types::PhoneCall) -> PhoneRoute {
    let tl::enums::PhoneCallProtocol::Protocol(protocol) = &call.protocol;
    PhoneRoute {
        servers: call.connections.iter().map(server).collect(),
        versions: protocol.library_versions.clone(),
        direct: call.p2p_allowed,
        parameters: call.custom_parameters.as_ref().map(|data| {
            let tl::enums::DataJson::Json(json) = data;
            json.data.clone()
        }),
    }
}

fn server(raw: &tl::enums::PhoneConnection) -> PhoneServer {
    match raw {
        tl::enums::PhoneConnection::Connection(c) => PhoneServer {
            id: c.id,
            ipv4: c.ip.clone(),
            ipv6: c.ipv6.clone(),
            port: c.port as u16,
            username: None,
            password: None,
            turn: true,
            stun: false,
            tcp: c.tcp,
            peer_tag: Some(c.peer_tag.clone()),
        },
        tl::enums::PhoneConnection::Webrtc(c) => PhoneServer {
            id: c.id,
            ipv4: c.ip.clone(),
            ipv6: c.ipv6.clone(),
            port: c.port as u16,
            username: Some(c.username.clone()),
            password: Some(c.password.clone()),
            turn: c.turn,
            stun: c.stun,
            tcp: false,
            peer_tag: None,
        },
    }
}

/// Слабые числа позволили бы вычислить ключ разговора, поэтому чужим не верим на слово.
fn trustworthy(g: i32, p: &[u8]) -> bool {
    (2..=7).contains(&g) && grammers_crypto::two_factor_auth::check_p_and_g(p, &g)
}

impl Telegram {
    pub async fn key_numbers(&self) -> Result<KeyNumbers> {
        let request = tl::functions::messages::GetDhConfig { version: 0, random_length: 256 };
        let tl::enums::messages::DhConfig::Config(config) = self.client.invoke(&request).await?
        else {
            bail!("Telegram не прислал числа для ключа");
        };
        let (g, p) = (config.g, config.p.clone());
        if !tokio::task::spawn_blocking(move || trustworthy(g, &p)).await? {
            bail!("Числа для ключа не прошли проверку");
        }
        Ok(KeyNumbers { g, p: config.p, random: config.random })
    }

    pub async fn request_phone(
        &self,
        user: i64,
        key_hash: Vec<u8>,
        video: bool,
        ours: &PhoneProtocol,
    ) -> Result<PhoneHandle> {
        let request = tl::functions::phone::RequestCall {
            video,
            user_id: self.input_user(user).await?,
            random_id: random_id() as i32,
            g_a_hash: key_hash,
            protocol: protocol(ours),
        };
        let answer = self.client.invoke(&request).await?;
        match self.phone_answer(answer).await {
            tl::enums::PhoneCall::Waiting(call) => {
                Ok(PhoneHandle { id: call.id, access_hash: call.access_hash })
            }
            _ => bail!("Telegram не начал звонок"),
        }
    }

    /// Говорит звонящему, что вызов дошёл: у него пойдут гудки.
    pub async fn phone_received(&self, call: &PhoneHandle) -> Result<()> {
        self.client.invoke(&tl::functions::phone::ReceivedCall { peer: call.input() }).await?;
        Ok(())
    }

    pub async fn accept_phone(
        &self,
        call: &PhoneHandle,
        key: Vec<u8>,
        ours: &PhoneProtocol,
    ) -> Result<()> {
        let request = tl::functions::phone::AcceptCall {
            peer: call.input(),
            g_b: key,
            protocol: protocol(ours),
        };
        let answer = self.client.invoke(&request).await?;
        // Обычно звонящий ещё не прислал свою половину: она придёт обновлением.
        let call = self.phone_answer(answer).await;
        self.phone_changed(call).await;
        Ok(())
    }

    pub async fn confirm_phone(
        &self,
        call: &PhoneHandle,
        key: Vec<u8>,
        fingerprint: i64,
        ours: &PhoneProtocol,
    ) -> Result<PhoneRoute> {
        let request = tl::functions::phone::ConfirmCall {
            peer: call.input(),
            g_a: key,
            key_fingerprint: fingerprint,
            protocol: protocol(ours),
        };
        let answer = self.client.invoke(&request).await?;
        match self.phone_answer(answer).await {
            tl::enums::PhoneCall::Call(call) => Ok(route(&call)),
            _ => bail!("Собеседник уже положил трубку"),
        }
    }

    pub async fn hang_up(&self, call: &PhoneHandle, reason: HangUp, seconds: u32) -> Result<()> {
        let request = tl::functions::phone::DiscardCall {
            video: false,
            peer: call.input(),
            duration: seconds as i32,
            reason: reason.raw(),
            connection_id: 0,
        };
        let updates = self.client.invoke(&request).await?;
        self.remember_updates(&updates).await;
        // Запись о звонке приходит сюда ответом, а не обновлением.
        for update in crate::chats::updates_of(&updates) {
            if let tl::enums::Update::NewMessage(update) = update {
                self.new_message(&update.message).await;
            }
        }
        Ok(())
    }

    pub async fn send_phone_data(&self, call: &PhoneHandle, data: Vec<u8>) -> Result<()> {
        let request = tl::functions::phone::SendSignalingData { peer: call.input(), data };
        self.client.invoke(&request).await?;
        Ok(())
    }

    async fn phone_answer(&self, answer: tl::enums::phone::PhoneCall) -> tl::enums::PhoneCall {
        let tl::enums::phone::PhoneCall::Call(answer) = answer;
        self.remember(&answer.users, &[]).await;
        answer.phone_call
    }

    pub(crate) async fn phone_changed(&self, call: tl::enums::PhoneCall) {
        use tl::enums::PhoneCall as C;
        let signal = match call {
            C::Requested(call) => {
                self.meet(call.admin_id).await;
                PhoneSignal::Incoming {
                    call: PhoneHandle { id: call.id, access_hash: call.access_hash },
                    user: self.directory.get(call.admin_id),
                    video: call.video,
                    key_hash: call.g_a_hash,
                }
            }
            C::Waiting(call) if call.receive_date.is_some() => PhoneSignal::Ringing { id: call.id },
            C::Accepted(call) => PhoneSignal::Accepted { id: call.id, key: call.g_b },
            C::Call(call) => PhoneSignal::Ready {
                id: call.id,
                route: route(&call),
                fingerprint: call.key_fingerprint,
                key: call.g_a_or_b,
            },
            C::Discarded(call) => {
                PhoneSignal::Ended { id: call.id, reason: HangUp::from_raw(call.reason.as_ref()) }
            }
            C::Waiting(_) | C::Empty(_) => return,
        };
        self.phone_signal(signal);
    }

    pub(crate) fn phone_signal(&self, signal: PhoneSignal) {
        (self.listeners.call)(CallSignal::Phone(signal));
    }

    pub fn person(&self, id: i64) -> User {
        self.directory.get(id)
    }

    /// Мы сами — для списка участников личного звонка.
    pub fn me(&self) -> Result<User> {
        let id = self.directory.me();
        (id != 0).then(|| self.directory.get(id)).context("вход не выполнен")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_numbers_are_refused() {
        assert!(!trustworthy(3, &[7; 256]), "не простое");
        assert!(!trustworthy(3, &[7; 32]), "короткое");
        assert!(!trustworthy(1, &[7; 256]));
    }

    #[test]
    fn relays_and_open_servers_are_told_apart() {
        let relay = tl::types::PhoneConnection {
            tcp: true,
            id: 1,
            ip: "1.2.3.4".into(),
            ipv6: String::new(),
            port: 50_000,
            peer_tag: vec![9; 16],
        };
        let relay = server(&relay.into());
        assert!(relay.turn && relay.tcp && !relay.stun);
        assert_eq!((relay.port, relay.peer_tag), (50_000, Some(vec![9; 16])));
        let open = tl::types::PhoneConnectionWebrtc {
            turn: false,
            stun: true,
            id: 2,
            ip: "1.2.3.4".into(),
            ipv6: String::new(),
            port: 3478,
            username: "a".into(),
            password: "b".into(),
        };
        let open = server(&open.into());
        assert!(open.stun && !open.turn && open.peer_tag.is_none());
        assert_eq!(open.password.as_deref(), Some("b"));
    }
}
