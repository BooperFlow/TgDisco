use grammers_mtsender::InvocationError;

/// Объясняет ошибку человеческим языком.
pub fn explain(error: &anyhow::Error) -> String {
    let invocation = error.chain().find_map(|e| e.downcast_ref::<InvocationError>());
    match invocation {
        Some(InvocationError::Rpc(rpc)) => rpc_text(&rpc.name, rpc.value),
        Some(
            InvocationError::Io(_) | InvocationError::Transport(_) | InvocationError::Dropped(_),
        ) => "Нет связи с Telegram. Проверьте интернет или VPN.".into(),
        _ => format!("{error:#}"),
    }
}

/// Telegram ответил отказом: ждать и повторять бесполезно, в отличие от пропавшей сети.
pub fn is_refusal(error: &anyhow::Error) -> bool {
    let invocation = error.chain().find_map(|e| e.downcast_ref::<InvocationError>());
    matches!(invocation, Some(InvocationError::Rpc(rpc))
        if (400..500).contains(&rpc.code) && rpc.code != 420)
}

fn rpc_text(name: &str, value: Option<u32>) -> String {
    let text = match name {
        "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => {
            "Telegram не принял api_id и api_hash. Проверьте их на my.telegram.org."
        }
        "PHONE_NUMBER_INVALID" => "Неверный номер телефона. Введите его с кодом страны.",
        "PHONE_NUMBER_BANNED" => "Этот номер заблокирован в Telegram.",
        "PHONE_CODE_INVALID" | "PHONE_CODE_EMPTY" => "Неверный код.",
        "PHONE_CODE_EXPIRED" => "Код устарел. Запросите новый.",
        "PASSWORD_HASH_INVALID" => "Неверный пароль.",
        "AUTH_KEY_UNREGISTERED" | "SESSION_REVOKED" => "Сеанс завершён. Войдите заново.",
        "CHAT_ADMIN_REQUIRED" | "RIGHT_FORBIDDEN" => "Для этого нужны права администратора.",
        "CHAT_WRITE_FORBIDDEN" | "CHAT_SEND_PLAIN_FORBIDDEN" => "Здесь нельзя писать.",
        "TOPIC_CLOSED" => "Канал закрыт для сообщений.",
        "GROUPCALL_FORBIDDEN" => "Голосовой чат завершён или недоступен.",
        "GROUPCALL_NOT_MODIFIED" => "Состояние звонка не изменилось.",
        "USER_PRIVACY_RESTRICTED" => "Этот человек запретил себе звонить.",
        "USER_IS_BLOCKED" | "YOU_BLOCKED_USER" => {
            "Позвонить нельзя: один из вас заблокировал другого."
        }
        "PARTICIPANT_VERSION_OUTDATED" => {
            "У собеседника слишком старый Telegram: он не сможет ответить."
        }
        "CALL_OCCUPY_FAILED" | "CALL_ALREADY_DECLINED" => "Звонок уже завершён.",
        "CALL_PROTOCOL_LAYER_INVALID" | "CALL_PROTOCOL_COMPAT_LAYER_INVALID" => {
            "Приложения не нашли общего способа связи: обновите оба."
        }
        "TOPIC_NOT_MODIFIED" => "Ничего не изменилось.",
        "PARTICIPANT_JOIN_MISSING" => "Соединение со звонком потеряно.",
        "INVITE_HASH_EXPIRED" | "INVITE_HASH_INVALID" => "Ссылка-приглашение не работает.",
        "INVITE_REQUEST_SENT" => "Заявка отправлена, ждите одобрения.",
        "USER_ALREADY_PARTICIPANT" => "Вы уже участник.",
        "CHANNELS_TOO_MUCH" => "В этом аккаунте слишком много групп.",
        "USER_RESTRICTED" => "Telegram временно ограничил ваш аккаунт.",
        "USERNAME_INVALID" => {
            "Такое имя пользователя не подходит: нужны латиница и цифры, от 5 знаков."
        }
        "PREMIUM_ACCOUNT_REQUIRED" | "PRIVACY_PREMIUM_REQUIRED" => {
            "Telegram разрешает это только с Premium."
        }
        "AUTOARCHIVE_NOT_AVAILABLE" => "Для вашего аккаунта Telegram это пока не включил.",
        "FRESH_RESET_AUTHORISATION_FORBIDDEN" | "FRESH_CHANGE_PHONE_FORBIDDEN" => {
            "Вы вошли недавно. Управлять другими сеансами отсюда можно будет через сутки."
        }
        "PHOTO_CROP_SIZE_SMALL" | "PHOTO_INVALID_DIMENSIONS" | "IMAGE_PROCESS_FAILED" => {
            "Эта картинка не подходит: нужна не меньше 160 точек по каждой стороне."
        }
        "BIRTHDAY_INVALID" => "Такой даты рождения не бывает.",
        "USERNAME_OCCUPIED" => "Это имя пользователя уже занято.",
        "USERNAME_NOT_MODIFIED" | "CHAT_NOT_MODIFIED" | "CHAT_ABOUT_NOT_MODIFIED" => {
            "Ничего не изменилось."
        }
        "ABOUT_TOO_LONG" => "Слишком длинный текст о себе.",
        "USER_ADMIN_INVALID" => "У этого человека прав не меньше, чем у вас.",
        "USER_CREATOR" => "Владелец не может выйти, пока не передаст группу.",
        "VOICE_MESSAGES_FORBIDDEN" | "CHAT_SEND_VOICES_FORBIDDEN" => {
            "Сюда нельзя отправлять голосовые сообщения."
        }
        "CHAT_SEND_STICKERS_FORBIDDEN" => "Здесь нельзя отправлять стикеры.",
        "MESSAGE_TOO_LONG" => "Сообщение слишком длинное.",
        "MESSAGE_NOT_MODIFIED" => "Текст не изменился.",
        "Timeout" => "Telegram не ответил вовремя. Попробуйте ещё раз.",
        "FLOOD_WAIT" | "SLOWMODE_WAIT" | "FLOOD_PREMIUM_WAIT" => {
            return format!("Слишком часто. Подождите {} с.", value.unwrap_or(1));
        }
        _ => return format!("Telegram ответил ошибкой {name}"),
    };
    text.into()
}

#[cfg(test)]
mod tests {
    use anyhow::Context;
    use grammers_mtsender::RpcError;

    use super::*;

    #[test]
    fn only_a_clear_no_stops_the_retries() {
        let refused = |code| {
            let name = "ANY".into();
            let rpc = RpcError { code, name, value: None, caused_by: None };
            is_refusal(&anyhow::Error::from(InvocationError::Rpc(rpc)).context("вход"))
        };
        assert!(refused(400) && refused(406));
        assert!(!refused(420) && !refused(500) && !refused(-503));
        assert!(!is_refusal(&anyhow::Error::from(InvocationError::Dropped("нет сети"))));
    }

    #[test]
    fn finds_rpc_error_under_context() {
        let rpc = InvocationError::Rpc(RpcError {
            code: 420,
            name: "FLOOD_WAIT".into(),
            value: Some(31),
            caused_by: None,
        });
        let error = Err::<(), _>(rpc).context("отправка").unwrap_err();
        assert_eq!(explain(&error), "Слишком часто. Подождите 31 с.");
        assert_eq!(explain(&anyhow::anyhow!("просто текст")), "просто текст");
    }
}
