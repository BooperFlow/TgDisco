# Плагины TgDisco

Плагин — это папка или zip-архив с файлом `plugin.json`. Он может:

- добавлять команды чата (`/roll 3d6`);
- показывать свою панель сбоку от чата;
- реагировать на сообщения и на то, кто говорит в канале;
- менять внешний вид приложения.

Готовые примеры лежат в [`plugins/`](../plugins): `dice` (команда), `airtime` (панель),
`theme-sunset` (тема).

## Установка

**Настройки → Плагины → Установить из zip.** Новый плагин выключен. При включении TgDisco
покажет, какие права он просит. Если новая версия попросит больше прав, её нужно будет
одобрить ещё раз.

На компьютере там же есть кнопка «Открыть папку»: так удобнее во время разработки.

Архив собирается из содержимого папки или из самой папки:

```sh
cd plugins && zip -r dice.zip dice
```

Ограничения: 10 МБ в архиве, 40 МБ после распаковки, 500 файлов.

## plugin.json

```json
{
  "id": "dice",
  "name": "Кубики",
  "version": "1.0.0",
  "author": "Вы",
  "description": "Команда /roll бросает кубики",
  "main": "main.js",
  "style": "theme.css",
  "panel": false,
  "permissions": ["voice.read"],
  "hosts": ["api.example.com"]
}
```

| Поле | Зачем |
| --- | --- |
| `id` | Строчные латинские буквы, цифры и дефис; совпадает с именем папки |
| `name`, `version` | Обязательны, показываются в списке |
| `main` | Скрипт (ES-модуль). У чистой темы его нет |
| `style` | CSS, который применяется ко всему приложению |
| `panel` | `true` — страница плагина видна как панель |
| `permissions` | Права, см. ниже |
| `hosts` | Хосты, к которым можно обращаться по HTTPS |

## Права

| Право | Что даёт |
| --- | --- |
| `messages.read` | События о новых и изменённых сообщениях **во всех чатах** |
| `messages.send` | `sendMessage`: сообщения от имени пользователя, до 15 в минуту |
| `voice.read` | События о том, кто в канале и кто говорит |
| `voice.control` | Управление микрофоном, звуком и пресетами |

Без прав работают команды чата, `notice` и `storage`.

## API

Скрипту доступен объект `tgdisco`.

```js
// Команда чата. Возвращённый текст отправляется как сообщение пользователя.
tgdisco.command("hi", "Поздороваться", (args, chat) => `Привет, ${args || "всем"}!`);

// События. Функция возвращает отписку.
const stop = tgdisco.on("message", (message) => {
  if (!message.outgoing && message.text === "пинг") {
    tgdisco.sendMessage(message.chat_id, "понг", message.topic_id);
  }
});

// Всплывающее уведомление.
await tgdisco.notice("Готово");

// Голос (право voice.control).
await tgdisco.voice.setMuted(true);
await tgdisco.voice.setDeafened(false);
await tgdisco.voice.setPreset("noisy"); // clear, noisy, gaming, speakers, podcast, music

// Хранилище плагина: любые JSON-значения, до 256 КБ всего.
await tgdisco.storage.set("count", 5);
const count = await tgdisco.storage.get("count"); // null, если ещё не записано
```

| Событие | Данные |
| --- | --- |
| `message`, `edited` | `{ id, chat_id, topic_id, author: { id, name }, text, date, outgoing, … }` |
| `voice` | `{ status, room_id, channel_name, muted, deafened, participants: [{ user, muted }], … }` |
| `speaking` | Список id тех, кто говорит прямо сейчас |

`status` — `idle`, `connecting`, `connected` или `reconnecting`.

Имена и тексты пишут другие люди. Выводите их через `textContent`, а не `innerHTML`.

## Темы

Файл `style` подключается ко всему приложению. Проще всего переопределить переменные:

```css
:root {
  --main: #221817;
  --accent: #ff9d5c;
}
```

Полный список — в начале [`ui/style.css`](../ui/style.css).

## Безопасность

Плагин работает в изолированном фрейме. Ему недоступны ключи API, сессия Telegram, файлы,
страница приложения и другие плагины. Каждый вызов дополнительно проверяется в Rust, а сеть
закрыта политикой CSP для всего, кроме хостов из `hosts`.

Тем не менее ставьте только плагины, которым доверяете:

- плагин с `messages.read` видит переписку, а с `messages.send` или `hosts` может её передать;
- CSP не закрывает в браузерах всё: теоретически данные можно вынести через WebRTC или
  DNS-запросы, даже если `hosts` пуст;
- CSS темы может скрыть или подменить любую часть окна.
