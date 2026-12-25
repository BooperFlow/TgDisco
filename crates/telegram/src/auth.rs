use anyhow::{Context, Result, bail};
use base64::Engine;
use grammers_client::SignInError;
use grammers_client::client::{LoginToken, PasswordToken};
use grammers_client::peer::Peer;
use grammers_mtsender::InvocationError;
use grammers_session::Session;
use grammers_session::types::{PeerId, PeerInfo};
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};
use tgd_shared::{AuthState, User};

use crate::Telegram;

/// Ключи приложения с my.telegram.org.
#[derive(Clone, Serialize, Deserialize)]
pub struct ApiCredentials {
    pub id: i32,
    pub hash: String,
}

/// Ключ не должен попасть в журнал через `{:?}`.
impl std::fmt::Debug for ApiCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiCredentials").finish_non_exhaustive()
    }
}

impl ApiCredentials {
    pub fn parse(id: &str, hash: &str) -> Result<Self> {
        let id = id.trim().parse().ok().filter(|id| *id > 0).context("api_id — это число")?;
        let hash = hash.trim().to_ascii_lowercase();
        if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("api_hash состоит из 32 символов 0–9 и a–f");
        }
        Ok(Self { id, hash })
    }
}

#[derive(Default)]
pub(crate) struct LoginProgress {
    phone: String,
    code: Option<LoginToken>,
    password: Option<PasswordToken>,
}

/// Состояние входа по QR-коду.
pub enum QrStep {
    /// Показать ссылку в виде QR и спросить снова через пару секунд.
    Show(String),
    Done(AuthState),
}

impl Telegram {
    pub async fn auth_state(&self) -> Result<AuthState> {
        if self.client.is_authorized().await? {
            return self.ready().await;
        }
        let progress = self.login.lock().await;
        Ok(if let Some(token) = &progress.password {
            AuthState::NeedPassword { hint: token.hint().map(Into::into) }
        } else if progress.code.is_some() {
            AuthState::NeedCode { phone: progress.phone.clone() }
        } else {
            AuthState::NeedPhone
        })
    }

    pub async fn request_code(&self, phone: &str) -> Result<AuthState> {
        let phone: String = phone.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
        if phone.trim_start_matches('+').is_empty() {
            bail!("Введите номер телефона с кодом страны");
        }
        let token = self.client.request_login_code(&phone, &self.api.hash).await?;
        *self.login.lock().await =
            LoginProgress { phone: phone.clone(), code: Some(token), password: None };
        Ok(AuthState::NeedCode { phone })
    }

    pub async fn submit_code(&self, code: &str) -> Result<AuthState> {
        let code: String = code.chars().filter(char::is_ascii_digit).collect();
        let mut progress = self.login.lock().await;
        let token = progress.code.as_ref().context("сначала запросите код")?;
        match self.client.sign_in(token, &code).await {
            Ok(_) => {
                *progress = LoginProgress::default();
                self.ready().await
            }
            Err(SignInError::PasswordRequired(token)) => Ok(need_password(&mut progress, token)),
            Err(SignInError::InvalidCode) => bail!("Неверный код"),
            Err(SignInError::SignUpRequired) => {
                bail!(
                    "Аккаунта с этим номером нет. Создайте его в официальном приложении Telegram."
                )
            }
            Err(SignInError::Other(error)) => Err(error.into()),
            Err(error) => bail!("{error}"),
        }
    }

    pub async fn submit_password(&self, password: &str) -> Result<AuthState> {
        let mut progress = self.login.lock().await;
        let token = progress.password.take().context("пароль сейчас не нужен")?;
        match self.client.check_password(token, password).await {
            Ok(_) => {
                *progress = LoginProgress::default();
                self.ready().await
            }
            Err(SignInError::InvalidPassword(token)) => {
                progress.password = Some(token);
                bail!("Неверный пароль")
            }
            Err(error) => {
                // Параметры проверки одноразовые: без новых следующая попытка невозможна.
                progress.password = self.password_token().await.ok();
                match error {
                    SignInError::Other(error) => Err(error.into()),
                    other => bail!("{other}"),
                }
            }
        }
    }

    /// Возвращает к вводу номера.
    pub async fn restart_login(&self) -> AuthState {
        *self.login.lock().await = LoginProgress::default();
        AuthState::NeedPhone
    }

    pub async fn qr_login(&self) -> Result<QrStep> {
        use tl::enums::auth::LoginToken as Token;
        let request = tl::functions::auth::ExportLoginToken {
            api_id: self.api.id,
            api_hash: self.api.hash.clone(),
            except_ids: Vec::new(),
        };
        let mut answer = self.client.invoke(&request).await;
        if let Ok(Token::MigrateTo(target)) = &answer {
            // Аккаунт живёт в другом дата-центре: переезжаем и завершаем вход там.
            let (dc, token) = (target.dc_id, target.token.clone());
            self.session.set_home_dc_id(dc).await?;
            answer = self.client.invoke(&tl::functions::auth::ImportLoginToken { token }).await;
        }
        match answer {
            Ok(Token::Token(token)) => {
                let token = base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(token.token);
                Ok(QrStep::Show(format!("tg://login?token={token}")))
            }
            Ok(Token::Success(_)) => Ok(QrStep::Done(self.ready().await?)),
            Ok(Token::MigrateTo(_)) => {
                bail!("Telegram дважды перенаправил вход, попробуйте ещё раз")
            }
            Err(error) if error.is("SESSION_PASSWORD_NEEDED") => {
                let token = self.password_token().await?;
                let mut progress = self.login.lock().await;
                Ok(QrStep::Done(need_password(&mut progress, token)))
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn password_token(&self) -> Result<PasswordToken, InvocationError> {
        let password = self.client.invoke(&tl::functions::account::GetPassword {}).await?;
        let tl::enums::account::Password::Password(password) = password;
        Ok(PasswordToken::new(password))
    }

    async fn ready(&self) -> Result<AuthState> {
        Ok(AuthState::Ready { me: self.load_me().await? })
    }

    /// Чей вход сохранён в файле сессии; саму его годность знает только Telegram.
    pub async fn saved_owner(&self) -> Option<i64> {
        match self.session.peer(PeerId::self_user()).await {
            Ok(Some(PeerInfo::User { id, .. })) => Some(id),
            _ => None,
        }
    }

    async fn load_me(&self) -> Result<User> {
        let me = self.client.get_me().await?;
        let peer = Peer::User(me);
        self.session.cache_peer((&peer).into()).await?;
        let card = self.directory.remember_peer(&peer);
        self.directory.set_me(card.id);
        Ok(card)
    }
}

fn need_password(progress: &mut LoginProgress, token: PasswordToken) -> AuthState {
    let hint = token.hint().map(Into::into);
    progress.code = None;
    progress.password = Some(token);
    AuthState::NeedPassword { hint }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_api_credentials_and_hides_them_from_logs() {
        let hash = "0123456789ABCDEF0123456789abcdef";
        let api = ApiCredentials::parse(" 12345 ", hash).unwrap();
        assert_eq!((api.id, api.hash.as_str()), (12345, "0123456789abcdef0123456789abcdef"));
        assert!(!format!("{api:?}").contains("0123"));
        assert!(ApiCredentials::parse("abc", hash).is_err());
        assert!(ApiCredentials::parse("1", "короткий").is_err());
    }
}
