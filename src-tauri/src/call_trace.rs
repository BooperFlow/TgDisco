//! Почему не установилась связь с голосовым сервером.
//!
//! Библиотека звонков пишет сотни строк на каждое подключение. Здесь из них остаётся короткая
//! сводка без адресов: через какие сети шли, сколько проверок отправили и сколько вернулось.

use std::sync::LazyLock;

use parking_lot::Mutex;
use regex::Regex;

/// Дальше идут повторы: сеть перебирают заново каждые пару секунд.
const STEPS: usize = 24;

#[derive(Default)]
struct Trace {
    /// Сети компьютера, как их назвала система: «Ethernet», «WireGuard», «Hyper-V».
    networks: Vec<String>,
    /// Адреса сервера из ответа Telegram.
    server: String,
    sent: u32,
    answered: u32,
    from_server: u32,
    steps: Vec<String>,
}

static TRACE: Mutex<Option<Trace>> = Mutex::new(None);

/// Начинается новое подключение.
pub fn begin() {
    *TRACE.lock() = Some(Trace::default());
}

/// Связь установлена, следить больше не за чем.
pub fn forget() {
    *TRACE.lock() = None;
}

/// Ответ Telegram с адресами голосового сервера.
pub fn server(params: &str) {
    if let Some(trace) = &mut *TRACE.lock() {
        trace.server(params);
    }
}

/// Строка журнала библиотеки.
pub fn line(text: &str) {
    if let Some(trace) = &mut *TRACE.lock() {
        trace.line(text);
    }
}

impl Trace {
    fn server(&mut self, params: &str) {
        let json: serde_json::Value = serde_json::from_str(params).unwrap_or_default();
        let addresses: Vec<_> = json["transport"]["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|candidate| {
                let text = |name: &str| candidate[name].as_str().unwrap_or("?").to_owned();
                format!("{}/{}:{}", place(&text("ip")), text("protocol"), text("port"))
            })
            .collect();
        self.server = match addresses.is_empty() {
            false => addresses.join(", "),
            // Крупные звонки идут не через голосовой сервер, а как трансляция.
            true if json.get("stream").is_some() => "трансляция".into(),
            true => "адресов нет".into(),
        };
    }

    fn line(&mut self, text: &str) {
        static ROUTE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"Net\[([^:\]]+):.*?->.*?:(udp|tcp|ssltcp):([^|]+):\d+\|")
                .expect("проверено тестом")
        });
        static NETWORK: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"Net\[([^:\]]+):(.+)/\d+:([^:\]]+):id=").expect("проверено тестом")
        });
        if text.contains("Sent STUN BINDING request") {
            self.sent += 1;
        } else if text.contains("Received STUN BINDING response") {
            self.answered += 1;
        } else if text.contains("Received STUN BINDING request") {
            self.from_server += 1;
        } else if text.starts_with("basic_port_allocator.cc") {
            // Внутренняя петля есть у всех и ничего не говорит.
            if let Some(found) = NETWORK.captures(text)
                && &found[3] != "Loopback"
            {
                let network = format!("{} ({}, {})", &found[1], place(&found[2]), &found[3]);
                if !self.networks.contains(&network) {
                    self.networks.push(network);
                }
            }
        } else if let Some(step) = step(text, &ROUTE)
            && self.steps.len() < STEPS
            && !self.steps.contains(&step)
        {
            self.steps.push(step);
        }
    }

    fn reason(&self) -> Option<&'static str> {
        // Без ответа Telegram до проверок дело не дошло: это уже другая ошибка.
        if self.server.is_empty() {
            return None;
        }
        if self.networks.is_empty() {
            return Some("Не нашлось сети, через которую можно говорить");
        }
        let silent = self.answered == 0 && self.from_server == 0;
        (self.sent > 0 && silent).then_some(
            "Голосовой сервер Telegram не отвечает: голос не пропускает VPN, брандмауэр или \
             провайдер. Попробуйте включить или выключить VPN",
        )
    }
}

/// Заметное событие подключения, если строка о нём.
fn step(text: &str, route: &Regex) -> Option<String> {
    let route = || match route.captures(text) {
        Some(found) => format!("{} → {}/{}", &found[1], place(&found[3]), &found[2]),
        None => "?".into(),
    };
    if text.contains("Connection created") {
        Some(format!("путь {}", route()))
    } else if text.contains("New selected connection: Conn") {
        Some(format!("выбран путь {}", route()))
    } else if let Some((_, states)) = text.split_once("Transport channel state changed ") {
        Some(format!("транспорт {states}"))
    } else if let Some((_, rest)) = text.split_once("STUN BINDING error response: ") {
        // Дальше в строке идёт адрес.
        Some(format!("отказ сервера: {}", rest.split(" from ").next().unwrap_or(rest)))
    } else if text.contains("Start DTLS handshake") {
        Some("DTLS начат".into())
    } else if text.contains("DTLS handshake complete") {
        Some("DTLS готов".into())
    } else if text.contains("DTLS") && text.contains("rror") {
        Some("ошибка DTLS".into())
    } else {
        None
    }
}

/// Записывает сводку в журнал и называет вероятную причину, если она видна.
pub fn explain() -> Option<&'static str> {
    let trace = TRACE.lock().take()?;
    tracing::warn!(
        "связь: сети: {}; сервер: {}; проверок отправлено {}, ответов {}, от сервера {}; {}",
        if trace.networks.is_empty() { "нет".into() } else { trace.networks.join(", ") },
        if trace.server.is_empty() { "ещё не ответил" } else { &trace.server },
        trace.sent,
        trace.answered,
        trace.from_server,
        trace.steps.join("; "),
    );
    trace.reason()
}

#[cfg(test)]
pub fn sent() -> u32 {
    TRACE.lock().as_ref().map_or(0, |trace| trace.sent)
}

/// Что за адрес, вместо самого адреса: журнал люди публикуют.
fn place(address: &str) -> &'static str {
    let address = address.trim_matches(['[', ']']);
    if address.matches(':').count() > 1 {
        // Блоки Telegram в IPv6.
        return if address.starts_with("2001:b28:f23") || address.starts_with("2001:67c:4e8") {
            "Telegram IPv6"
        } else {
            "IPv6"
        };
    }
    let mut parts = address.split('.').map_while(|part| part.parse::<u8>().ok());
    match (parts.next(), parts.next()) {
        (Some(10), _) | (Some(192), Some(168)) | (Some(172), Some(16..=31)) => "домашняя сеть",
        (Some(100), Some(64..=127)) => "сеть провайдера или VPN",
        (Some(169), Some(254)) => "без адреса",
        (Some(149), Some(154)) | (Some(91), Some(105 | 108)) | (Some(95), Some(161)) => "Telegram",
        (Some(185), Some(76)) => "Telegram",
        (Some(_), Some(_)) => "интернет",
        _ => "?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONN: &str = "Conn[559b5680:transport:Net[Microsoft:10.1.0.x/32:Ethernet:id=1]:Mx+X12i5:0:0:host:udp:10.1.0.x:63049->fkFrSzGR:0:2130706431:host:udp:149.154.167.x:32001|C--W|-|0|0|9115038259943047167|-]";
    const ANSWER: &str = r#"{"transport":{"candidates":[
        {"ip":"149.154.167.40","port":"32001","protocol":"udp"},
        {"ip":"2001:67c:4e8:f002::a","port":"32001","protocol":"udp"}]}}"#;

    /// Строки взяты из настоящего журнала.
    #[test]
    fn log_becomes_a_short_story() {
        let mut trace = Trace::default();
        trace.server(ANSWER);
        for text in [
            "basic_port_allocator.cc:703 Net[Microsoft:10.1.0.x/32:Ethernet:id=1]",
            "basic_port_allocator.cc:703 Net[WireGuard:2003:c8:2701:x:x:x:x:x/64:VPN:id=4]",
            "basic_port_allocator.cc:703 Net[Software:127.0.0.x/32:Loopback:id=2]",
            "p2p_transport_channel.cc:1958 Channel[transport|0|__: Transport channel state changed from 0 to 2",
        ] {
            trace.line(text);
        }
        for _ in 0..3 {
            trace.line(&format!("connection.cc:269 {CONN}: Connection created"));
            trace.line(&format!("connection.cc:1652 {CONN}: Sent STUN BINDING request, id=6f69"));
        }
        assert_eq!(
            trace.networks,
            ["Microsoft (домашняя сеть, Ethernet)", "WireGuard (IPv6, VPN)"]
        );
        assert_eq!(trace.server, "Telegram/udp:32001, Telegram IPv6/udp:32001");
        assert_eq!(trace.steps, ["транспорт from 0 to 2", "путь Microsoft → Telegram/udp"]);
        assert_eq!((trace.sent, trace.answered, trace.from_server), (3, 0, 0));
        assert!(trace.reason().is_some_and(|reason| reason.contains("VPN")));

        trace.line(&format!("connection.cc:1528 {CONN}: Received STUN BINDING response, id=6f69"));
        assert!(trace.reason().is_none(), "сервер отвечал — VPN ни при чём");
    }

    #[test]
    fn refusals_keep_their_code_but_not_the_address() {
        let mut trace = Trace::default();
        trace.line("port.cc:527 Port[1]: Received STUN BINDING error response: class=4 number=87 reason='Role Conflict' from 192.168.178.x:40869");
        assert_eq!(trace.steps, ["отказ сервера: class=4 number=87 reason='Role Conflict'"]);
        assert!(trace.reason().is_none(), "Telegram ещё не прислал адреса");
    }
}
