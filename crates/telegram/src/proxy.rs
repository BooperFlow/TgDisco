//! Прокси SOCKS5 для связи с Telegram.

use anyhow::{Context, Result, bail};
use tgd_shared::ProxySettings;

/// Адрес для grammers. Имя узла находим сами: его собственный поиск не работает на Android.
pub(crate) async fn address(proxy: &ProxySettings) -> Result<String> {
    let host = proxy.host.trim();
    if host.is_empty() || proxy.port == 0 {
        bail!("Укажите адрес и порт прокси");
    }
    let access = access(&proxy.user, &proxy.password)?;
    let found = tokio::net::lookup_host((host, proxy.port)).await;
    let place = found
        .ok()
        .and_then(|mut places| places.next())
        .context("Прокси с таким адресом не найден")?;
    Ok(format!("socks5://{access}{place}"))
}

/// grammers берёт имя и пароль из адреса как есть, поэтому то, что адрес исказил бы, не годится.
fn access(user: &str, password: &str) -> Result<String> {
    let broken = |c: char| !c.is_ascii_graphic() || "\"#<>?`{}/:;=@[\\]^|".contains(c);
    if user.contains(broken) || password.contains(broken) {
        bail!("Имя и пароль прокси могут состоять из латинских букв, цифр и простых знаков");
    }
    Ok(match (user, password) {
        ("", _) => String::new(),
        (user, password) => format!("{user}:{password}@"),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::{ApiCredentials, Listeners, Telegram};

    fn proxy(host: &str, user: &str, password: &str) -> ProxySettings {
        ProxySettings {
            enabled: true,
            host: host.into(),
            port: 1080,
            user: user.into(),
            password: password.into(),
        }
    }

    #[tokio::test]
    async fn addresses_are_complete() {
        assert_eq!(address(&proxy("127.0.0.1", "", "")).await.unwrap(), "socks5://127.0.0.1:1080");
        let private = address(&proxy(" ::1 ", "me", "pa-ss%1")).await.unwrap();
        assert_eq!(private, "socks5://me:pa-ss%1@[::1]:1080");
    }

    #[tokio::test]
    async fn what_would_be_misread_is_refused() {
        assert!(address(&proxy("", "", "")).await.is_err());
        for password in ["a@b", "a:b", "пароль", "a b", "a/b"] {
            assert!(address(&proxy("127.0.0.1", "me", password)).await.is_err(), "{password}");
        }
    }

    /// Прокси, который узнаёт у клиента всё, что тому положено сказать, и на этом прощается.
    async fn greet(server: tokio::net::TcpListener) -> std::io::Result<(String, String, u16)> {
        let (mut client, _) = server.accept().await?;
        let mut head = [0; 2];
        client.read_exact(&mut head).await?;
        let mut methods = vec![0; head[1].into()];
        client.read_exact(&mut methods).await?;
        assert!(methods.contains(&2), "клиент согласен на вход по паролю");
        client.write_all(&[5, 2]).await?;
        client.read_u8().await?;
        let mut words = Vec::new();
        for _ in 0..2 {
            let mut word = vec![0; client.read_u8().await?.into()];
            client.read_exact(&mut word).await?;
            words.push(String::from_utf8_lossy(&word).into_owned());
        }
        client.write_all(&[1, 0]).await?;
        let mut request = [0; 4];
        client.read_exact(&mut request).await?;
        assert_eq!(request, [5, 1, 0, 1], "нужно соединение с адресом IPv4");
        client.read_u32().await?;
        let port = client.read_u16().await?;
        Ok((words.remove(0), words.remove(0), port))
    }

    #[tokio::test]
    async fn telegram_is_reached_through_the_proxy() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut proxy = proxy("127.0.0.1", "me", "pa-ss%1");
        proxy.port = server.local_addr().unwrap().port();
        let folder = std::env::temp_dir().join(format!("tgdisco-proxy-{}", std::process::id()));
        let api = ApiCredentials::parse("1", &"0".repeat(32)).unwrap();
        let listeners = Listeners { app: Box::new(|_| {}), call: Box::new(|_| {}) };
        let telegram =
            Telegram::connect(api, &folder, &folder, listeners, Some(&proxy)).await.unwrap();
        let asking = tokio::spawn({
            let telegram = telegram.clone();
            async move { telegram.auth_state().await }
        });
        let met = tokio::time::timeout(Duration::from_secs(10), greet(server)).await;
        telegram.disconnect();
        // Оборванная попытка должна сразу вернуть ошибку, а не ждать ответа вечно.
        let ended = tokio::time::timeout(Duration::from_secs(5), asking).await;
        let _ = std::fs::remove_dir_all(&folder);
        let (user, password, port) = met.expect("клиент не пришёл").unwrap();
        assert_eq!((user.as_str(), password.as_str(), port), ("me", "pa-ss%1", 443));
        assert!(ended.expect("попытка зависла").unwrap().is_err());
    }
}
