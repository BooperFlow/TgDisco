const enter = async (page) => {
  await page.open();
  await page.click(".rail-item:not(.home)");
  await page.until(`document.querySelectorAll(".message").length > 5`, "история чата");
};

export default {
  "вход: ключи API уходят в бэкенд": async (page, assert) => {
    await page.open("?auth=api");
    await page.until(`!!document.querySelector(".steps")`);
    await page.shot("login-api");
    await page.run(`(() => { const [id, hash] = document.querySelectorAll("form input"); for (const [e, v] of [[id, "123"], [hash, "abc"]]) { e.value = v; e.dispatchEvent(new Event("input", { bubbles: true })); } })()`);
    await page.click("form button");
    await page.until(`window.mock.calls.some(([n]) => n === "save_api")`);
    assert.deepEqual(await page.called("save_api"), [{ id: "123", hash: "abc" }]);
  },

  "вход: номер и QR": async (page, assert) => {
    await page.open("?auth=phone");
    await page.click("button", "QR");
    await page.until(`!!document.querySelector(".qr svg")`);
    await page.click("button", "по номеру");
    await page.until(`!!document.querySelector("input[type=tel]")`);
    assert.match(await page.text(".login-card"), /Вход в Telegram/);
  },

  "чат: история, форматирование, отправка": async (page, assert) => {
    await enter(page);
    assert.equal(await page.text(".text code"), "cargo build --release");
    assert.equal(await page.text(".text a"), "https://example.com/rules");
    assert.match(await page.text(".service"), /создаёт канал/);
    await page.until(`document.querySelector(".picture img")?.naturalWidth > 0`, "картинка");
    await page.shot("chat");
    await page.type(".composer textarea", "привет");
    await page.key(".composer textarea", "Enter");
    await page.until(`[...document.querySelectorAll(".message .text")].at(-1).innerText === "привет"`);
    const [sent] = await page.called("send_text");
    assert.deepEqual(sent, { chatId: -1001, topicId: 1, replyTo: null, content: "привет" });
    assert.equal(await page.run(`document.querySelector(".composer textarea").value`), "");
    // Лента прокручивается в следующем кадре после того, как сообщение появилось.
    await page.until(`(() => { const l = document.querySelector(".messages"); return l.scrollHeight - l.scrollTop - l.clientHeight < 5; })()`, "лента прокручена вниз");
  },

  "чат: сообщения других каналов только увеличивают счётчик": async (page, assert) => {
    await enter(page);
    const before = await page.run(`document.querySelectorAll(".message").length`);
    await page.run(`void mock.emit("new_message", mock.message(mock.people[1], "мимо", 0, { topic_id: 9 }))`);
    await page.run(`void mock.emit("new_message", mock.message(mock.people[1], "сюда", 0))`);
    await page.until(`document.querySelectorAll(".message").length === ${before + 1}`);
    await page.until(`[...document.querySelectorAll(".channel")].find((e) => e.innerText.includes("правила")).innerText.includes("1")`);
    await page.run(`void mock.emit("messages_deleted", { chat_id: -1001, ids: [mock.message(mock.people[1], "", 0).id - 1] })`);
    await page.until(`document.querySelectorAll(".message").length === ${before}`);
  },

  "каналы: новый появляется сам, даже если Telegram отдал его не сразу": async (page, assert) => {
    await enter(page);
    await page.click(".server-menu");
    await page.click(".menu button", "Создать канал");
    await page.type(".dialog input", "мемы");
    await page.click(".dialog form > button", "Создать");
    await page.until(`document.querySelector(".sidebar")?.textContent.includes("мемы")`, "новый канал", 6000);
    assert.equal((await page.called("create_channel")).length, 1);
  },

  "чат: ответ, правка стрелкой вверх, Esc": async (page, assert) => {
    await enter(page);
    await page.click(".message [aria-label='Ответить']");
    assert.match(await page.text(".context"), /Отвечаем Костя/);
    await page.key(".composer textarea", "Escape");
    await page.until(`!document.querySelector(".context")`);
    await page.key(".composer textarea", "ArrowUp");
    await page.until(`document.querySelector(".composer textarea").value.startsWith("Я тоже")`);
    await page.type(".composer textarea", "исправлено");
    await page.key(".composer textarea", "Enter");
    await page.until(`window.mock.calls.some(([n]) => n === "edit_message")`);
    assert.equal((await page.called("edit_message"))[0].content, "исправлено");
  },

  "чат: поле ввода активно само, Esc сворачивает чат, черновик цел": async (page, assert) => {
    const active = `document.activeElement === document.querySelector(".composer textarea")`;
    await enter(page);
    await page.until(active, "поле активно сразу после открытия");
    // Щёлкнули мимо и начали печатать: первая же буква возвращает в поле.
    await page.run(`document.activeElement.blur()`);
    assert.equal(await page.run(active), false);
    await page.key("body", "ф");
    assert.equal(await page.run(active), true);
    // Поле выросло или открылась клавиатура: последнее сообщение остаётся на виду.
    await page.run(`void Array.from({ length: 40 }, (_, n) => 900 + n).forEach((id) => mock.emit("new_message", { ...mock.message(mock.people[1], "ещё " + id, 0), id, chat_id: -1001, topic_id: 1 }))`);
    const list = `document.querySelector(".messages")`;
    const gap = `${list}.scrollHeight - ${list}.clientHeight - ${list}.scrollTop`;
    await page.until(`${list}.innerText.includes("ещё 939") && ${gap} < 2`, "лента внизу");
    const height = await page.run(`${list}.clientHeight`);
    await page.run(`void (document.querySelector(".composer").style.paddingBottom = "300px")`);
    await page.until(`${list}.clientHeight < ${height} - 200 && ${gap} < 2`, "низ виден и с клавиатурой");
    await page.run(`void (${list}.scrollTop -= 200)`);
    await new Promise((resume) => setTimeout(resume, 1500));
    await page.run(`void (document.querySelector(".composer").style.paddingBottom = "")`);
    await page.until(`${list}.clientHeight === ${height} && Math.abs(${gap} - 200) < 2`, "и место чтения не сбилось");
    await page.type(".composer textarea", "недописано");
    await page.click(".message [aria-label='Ответить']");
    await page.key(".composer textarea", "Escape");
    await page.until(`!document.querySelector(".context")`);
    assert.equal(await page.run(`!!document.querySelector(".composer")`), true, "первое нажатие отменяет ответ");
    await page.key(".composer textarea", "Escape");
    await page.until(`!document.querySelector(".composer")`, "второе сворачивает чат");
    await page.click(".channel");
    await page.until(`document.querySelector(".composer textarea")?.value === "недописано"`, "черновик");
    // Окно поверх чата закрывается первым, и поле снова активно.
    await page.click(".user-card");
    await page.until(`!!document.querySelector(".dialog")`);
    await page.key("body", "Escape");
    await page.until(`!document.querySelector(".dialog")`);
    assert.equal(await page.run(`!!document.querySelector(".composer")`), true);
    await page.until(active, "поле активно после окна");
  },

  "личные: свежий диалог поднимается, счётчик не врёт, обрыв связи виден": async (page, assert) => {
    await page.open("?nolink");
    await page.until(`document.querySelector(".link-state")?.innerText.includes("Соединяемся")`, "строка о связи");
    await page.until(`getComputedStyle(document.querySelector(".link-state")).opacity === "1"`, "строка проступила");
    await page.shot("link-lost");
    const rows = `[...document.querySelectorAll(".sidebar .direct")].map((e) => e.innerText.replace(/\\s+/g, " ").trim())`;
    await page.until(`${rows}.length === 2`);
    const fresh = `void mock.emit("new_message", { ...mock.message(mock.people[3], "проснулся", 0), id: 7, chat_id: 4, topic_id: null })`;
    await page.run(fresh);
    await page.until(`${rows}[0].includes("проснулся")`, "диалог поднялся");
    // Повтор того же сообщения после обрыва не считается вторым.
    await page.run(fresh);
    await page.run(`void mock.emit("new_message", { ...mock.message(mock.people[0], "сам ответил", 0), id: 8, chat_id: 2, topic_id: null, outgoing: true })`);
    await page.until(`${rows}[0].includes("сам ответил")`, "свой ответ тоже поднимает");
    const [, other] = await page.run(rows);
    assert.match(other, /проснулся 1$/);
    await page.run(`void mock.emit("link", true)`);
    await page.until(`!document.querySelector(".link-state")`);
  },

  "плеер Android: звук вне страницы, видео в своём окне": async (page, assert) => {
    await page.open("?phone");
    await page.click(".rail-item:not(.home)");
    // На телефоне сервер открывается списком каналов, а не последним чатом.
    await page.click(".channel");
    await page.until(`document.querySelectorAll(".message").length > 5`, "история чата");
    assert.equal(await page.run(`document.querySelectorAll(".sound audio").length`), 0);
    await page.click(".sound.voice .round-button");
    await page.until(`!!document.querySelector(".player-strip")`, "полоска проигрывателя");
    const [{ tracks }] = await page.called("player_play");
    assert.deepEqual([tracks[0].key, tracks[0].unheard], ["voice", true]);
    await page.until(`!!document.querySelector(".sound.voice [aria-label='Пауза']")`);
    await page.until(`!document.querySelector(".sound.voice .unheard")`, "отметка снята");
    await page.shot("player-android");
    await page.click(".sound.voice .speed");
    await page.click(".player-strip [aria-label='Пауза']");
    await page.until(`!!document.querySelector(".sound.voice [aria-label='Слушать']")`);
    await page.click(".player-strip [aria-label='Закрыть проигрыватель']");
    await page.until(`!document.querySelector(".player-strip")`);
    assert.deepEqual(await page.called("player_control"), [{ action: "speed", value: 1.5 }, { action: "toggle", value: 0 }, { action: "stop", value: 0 }]);
    assert.equal((await page.called("media")).filter(({ key }) => key === "voice").length, 0, "страница файл не качает");
    await page.run(`[...document.querySelectorAll(".picture")].find((e) => e.querySelector(".play")).click()`);
    await page.until(`window.mock.calls.some(([n]) => n === "player_video")`);
    assert.equal((await page.called("player_video"))[0].key, "clip");
    assert.ok(!(await page.run(`!!document.querySelector(".viewer")`)));
  },

  "голосовые: волна, прослушивание, запись и отмена": async (page, assert) => {
    await enter(page);
    assert.equal(await page.run(`document.querySelectorAll(".sound.voice .wave i").length`), 50);
    assert.equal(await page.text(".sound.voice small"), "0:02");
    assert.equal(await page.run(`!!document.querySelector(".unheard")`), true);
    await page.run(`void (HTMLMediaElement.prototype.play = function () { this.dispatchEvent(new Event("play")); return Promise.resolve(); })`);
    await page.click(".sound.voice .round-button");
    await page.until(`document.querySelector(".sound.voice audio").readyState > 0`, "звук загружен");
    await page.until(`!!document.querySelector(".sound.voice [aria-label='Пауза']")`);
    assert.equal(await page.run(`!!document.querySelector(".unheard")`), false);
    assert.equal((await page.called("mark_heard")).length, 1);
    await page.run(`(() => { const w = document.querySelector(".wave"); const r = w.getBoundingClientRect(); w.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: r.left + r.width / 2, clientY: r.top + 5 })); })()`);
    await page.until(`Math.abs(document.querySelectorAll(".sound.voice .wave i.done").length - 25) < 3`, "перемотка по волне");
    await page.click("[aria-label='Записать голосовое']");
    await page.until(`document.querySelector(".record-time")?.innerText === "0:00"`);
    await page.run(`void mock.emit("mic_level", { input: 0.5, output: 0.6, open: true })`);
    await page.shot("recording");
    await page.click("[aria-label='Отменить запись']");
    await page.until(`!document.querySelector(".recorder")`);
    assert.equal((await page.called("cancel_voice_note")).length, 1);
    await page.click("[aria-label='Записать голосовое']");
    await page.until(`document.querySelector(".record-time")?.innerText === "0:00"`);
    const before = await page.run(`document.querySelectorAll(".sound.voice").length`);
    await page.click("[aria-label='Отправить голосовое']");
    await page.until(`document.querySelectorAll(".sound.voice").length === ${before + 1}`);
    assert.deepEqual(await page.called("send_voice_note"), [{ chatId: -1001, topicId: 1, replyTo: null }]);
    assert.equal((await page.called("cancel_voice_note")).length, 1, "отправленная запись не отменяется");
    assert.equal(await page.run(`!!document.querySelector(".recorder")`), false);
  },

  "стикеры: анимация, запасной эмодзи, панель и отправка": async (page, assert) => {
    await enter(page);
    await page.until(`!!document.querySelector(".sticker canvas")`, "анимация");
    const painted = `(() => { const c = document.querySelector(".sticker canvas"); const d = c.getContext("2d").getImageData(c.width >> 1, c.height >> 1, 1, 1).data; return d[0] > 200 && d[2] < 80 && d[3] === 255; })()`;
    await page.run(`void document.querySelector(".sticker").scrollIntoView()`);
    await page.until(painted, "оранжевый квадрат посередине");
    assert.equal(await page.run(`[...document.querySelectorAll(".text.big")].some((e) => e.innerText === "🦊")`), true);
    await page.click("[aria-label='Эмодзи и стикеры']");
    await page.click(".panel-tabs button", "Стикеры");
    await page.until(`document.querySelectorAll(".sticker-grid button").length === 24`, "пустые «Недавние» пропускаются");
    assert.equal(await page.text(".sticker-tabs .selected"), "Коты");
    await page.until(`!!document.querySelector(".sticker-grid img")`);
    await page.shot("sticker-panel");
    await page.click(".sticker-grid button");
    await page.until(`window.mock.calls.some(([n]) => n === "send_sticker")`);
    assert.deepEqual((await page.called("send_sticker"))[0], { chatId: -1001, topicId: 1, replyTo: null, id: "9007199254740910" });
    assert.equal(await page.run(`!!document.querySelector(".sticker-panel")`), false);
  },

  "фото: просмотр, увеличение двойным кликом, листание, закрытие": async (page, assert) => {
    await enter(page);
    await page.click(".message .picture");
    await page.until(`document.querySelector(".viewer img")?.naturalWidth > 0`);
    await page.shot("viewer");
    await page.run(`void document.querySelector(".viewer img").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`);
    await page.until(`document.querySelector(".viewer img").classList.contains("zoomed")`);
    assert.equal(await page.run(`!!document.querySelector("[aria-label='Предыдущее']")`), false);
    await page.run(`void window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }))`);
    await page.until(`!!document.querySelector(".viewer video")`);
    assert.equal(await page.run(`document.querySelector(".viewer video").controls`), false, "без встроенного полноэкранного режима");
    await page.click(".viewer [aria-label='Закрыть']");
    await page.until(`!document.querySelector(".viewer")`);
  },

  "профиль: из участников, из чата, из голоса; блокировка спрашивает": async (page, assert) => {
    await enter(page);
    const close = async () => {
      await page.click(".dialog [aria-label='Закрыть']");
      await page.until(`!document.querySelector(".dialog")`);
    };
    await page.click(".members .member", "Костя");
    await page.until(`document.querySelector(".profile-head")?.innerText.includes("Костя")`);
    assert.match(await page.text(".facts"), /\+7 900 000-00-00[^]*О себе[^]*@kostya/);
    await page.shot("profile");
    await close();
    await page.click(".message .author", "Лена");
    await page.until(`document.querySelector(".profile-head")?.innerText.includes("Лена")`);
    await close();
    await page.click(".voice-person", "Марат");
    await page.until(`document.querySelector(".profile-head")?.innerText.includes("Марат")`);
    assert.match(await page.text(".profile-head"), /был\(а\) (вчера|\d+ )/);
    await page.click(".fact.danger", "Заблокировать");
    await page.until(`document.querySelector(".dialog h1").innerText === "Заблокировать?"`);
    assert.deepEqual(await page.called("set_blocked"), []);
    await page.click(".dialog .danger-button");
    await page.until(`window.mock.calls.some(([n]) => n === "set_blocked")`);
    assert.deepEqual(await page.called("set_blocked"), [{ userId: 4, blocked: true }]);
  },

  "группа: настройки, права, участники": async (page, assert) => {
    await enter(page);
    await page.run(`void document.querySelector(".rail-item:not(.home)").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`);
    await page.until(`document.querySelectorAll(".group-members .member").length === 5`);
    await page.shot("group");
    await page.run(`(() => { const e = document.querySelector(".dialog form input"); e.value = "Ночные катки"; e.dispatchEvent(new Event("input", { bubbles: true })); })()`);
    await page.click(".dialog form button", "Сохранить");
    await page.until(`window.mock.calls.some(([n]) => n === "rename_group")`);
    assert.deepEqual(await page.called("rename_group"), [{ id: -1001, title: "Ночные катки" }]);
    assert.deepEqual(await page.called("describe_group"), [], "описание не меняли");
    await page.click(".dialog summary");
    await page.run(`void [...document.querySelectorAll(".dialog .row")].find((e) => e.innerText.includes("стикеры")).querySelector("input").click()`);
    await page.until(`window.mock.calls.some(([n]) => n === "set_group_permissions")`);
    const [{ permissions }] = await page.called("set_group_permissions");
    assert.deepEqual([permissions.stickers, permissions.media, permissions.pin], [false, true, false]);
    await page.click(".group-members .link", "Снять админа");
    await page.until(`window.mock.calls.some(([n, a]) => n === "set_admin" && a.admin === false && a.userId === 2)`);
    await page.click(".group-members .link.danger", "Удалить");
    await page.click(".dialog .danger-button");
    await page.until(`window.mock.calls.some(([n]) => n === "remove_member")`);
    await page.click(".server-menu");
    await page.click(".popover button", "Настройки группы");
    await page.until(`document.querySelector(".dialog h1")?.innerText === "Настройки группы"`);
  },

  "папки: перетаскивание, имя, сворачивание; архив отдельно": async (page, assert) => {
    await enter(page);
    const names = `[...document.querySelectorAll(".rail > .rail-item[title], .rail .folder")].filter((e) => !e.matches(".home, .add")).map((e) => e.title || "папка")`;
    assert.deepEqual(await page.run(names), ["Вечерние катки", "Музыканты", "Rust по-русски"]);
    const drag = (from, to, part) => page.run(`(() => {
      const [a, b] = [${JSON.stringify(from)}, ${JSON.stringify(to)}].map((t) => document.querySelector('.rail [title="' + t + '"]'));
      const r = b.getBoundingClientRect();
      const event = (type) => new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: new DataTransfer(), clientX: r.left + 5, clientY: r.top + r.height * ${part} });
      a.dispatchEvent(event("dragstart")); b.dispatchEvent(event("dragover")); b.dispatchEvent(event("drop")); a.dispatchEvent(event("dragend"));
    })()`);
    await drag("Rust по-русски", "Вечерние катки", 0.1);
    await page.until(`(${names})[0] === "Rust по-русски"`, "порядок");
    await drag("Музыканты", "Вечерние катки", 0.5);
    await page.until(`document.querySelectorAll(".folder.open > .rail-item").length === 3`, "папка с двумя серверами");
    // Всё стоит на одной линии, и значки не вылезают из папки.
    assert.deepEqual(await page.run(`[...new Set([...document.querySelectorAll(".rail-item, .rail .avatar, .folder")].map((e) => e.getBoundingClientRect()).map((r) => r.left + r.width / 2))]`), [36]);
    assert.equal(await page.run(`(() => { const f = document.querySelector(".folder").getBoundingClientRect(); return [...document.querySelectorAll(".folder .avatar")].every((e) => { const r = e.getBoundingClientRect(); return r.left > f.left && r.right < f.right && r.bottom < f.bottom; }); })()`), true);
    await page.shot("folders");
    await page.run(`void document.querySelector(".folder-button").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 80, clientY: 200 }))`);
    await page.click(".context-menu button", "Название");
    await page.until(`!!document.querySelector(".hues")`);
    await page.run(`(() => { const e = document.querySelector(".dialog form input"); e.value = "Игры"; e.dispatchEvent(new Event("input", { bubbles: true })); })()`);
    await page.click(".dialog form > button");
    await page.click(".folder-button");
    await page.until(`document.querySelectorAll(".folder .rail-item").length === 1 && document.querySelector(".folder-button").title === "Игры"`);
    await page.until(`mock.state.settings.folders[0]?.name === "Игры" && !mock.state.settings.folders[0].open`);
    assert.deepEqual(await page.run(`mock.state.settings.folders[0].servers`), [-1001, -1004]);
    await page.click(".rail-item[title='Архив']");
    await page.until(`document.querySelector(".sidebar").innerText.includes("Старый клан")`);
    await page.run(`void document.querySelector(".sidebar .direct").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 100, clientY: 100 }))`);
    await page.click(".context-menu button", "Вернуть из архива");
    await page.until(`document.querySelector(".rail [title='Старый клан']") !== null`);
    assert.deepEqual(await page.called("set_archived"), [{ chatId: -1003, archived: false }]);
  },

  "уведомления: заглушить канал, прочитать на другом устройстве, открыть по нажатию": async (page, assert) => {
    await enter(page);
    assert.deepEqual((await page.called("viewing")).at(-1), { chatId: -1001, topicId: 1 });
    await page.click(".main-title [aria-label='Уведомления']");
    await page.click(".popover button", "На 8 часов");
    await page.until(`!!document.querySelector(".channel.muted")`);
    assert.deepEqual(await page.called("mute_chat"), [{ chatId: -1001, topicId: 1, seconds: 28800 }]);
    const clips = `[...document.querySelectorAll(".channel")].find((e) => e.innerText.includes("клипы"))`;
    assert.equal(await page.run(`!!${clips}.querySelector(".badge")`), true);
    await page.run(`void mock.emit("read", { chat_id: -1001, topic_id: 7, up_to: 500, unread: 0 })`);
    await page.until(`!${clips}.querySelector(".badge")`, "счётчик погас");
    await page.run(`void mock.emit("open_chat", { chat_id: -1001, topic_id: 7 })`);
    await page.until(`document.querySelector(".main-title").innerText.includes("клипы")`);
    await page.run(`void mock.emit("open_chat", { chat_id: 2, topic_id: null })`);
    await page.until(`document.querySelector(".main-title").innerText.includes("Костя")`);
  },

  "голос: вход, сцена, видео в правильных цветах": async (page, assert) => {
    await enter(page);
    await page.until(`document.querySelectorAll(".voice-person").length === 2`, "кто сидит в чужом канале");
    await page.click(".channel.voice", "Общий");
    await page.until(`document.querySelectorAll(".tile").length === 5`, "плитки");
    assert.match(await page.text(".voice-bar"), /Голос подключён/);
    await page.until(`document.querySelector(".tile:not(.stream) canvas.live")`, "камера");
    // Читать WebGL-холст можно только через копию сразу после отрисовки, поэтому берём снимок.
    const [r, g, b] = await page.run(`(async () => { const c = document.querySelector("canvas.live"); const copy = document.createElement("canvas"); copy.width = c.width; copy.height = c.height; const x = copy.getContext("2d"); for (let i = 0; i < 200; i++) { x.drawImage(c, 0, 0); const p = x.getImageData(c.width - 10, c.height - 10, 1, 1).data; if (p[0] + p[1] + p[2] > 60) return [...p]; await new Promise(requestAnimationFrame); } return [0, 0, 0]; })()`);
    assert.ok(b > 120 && r < 60 && g < 60, `правая полоса должна быть синей, а не ${[r, g, b]}`);
    await page.click(".watch");
    await page.until(`document.querySelectorAll("canvas.live").length === 2`, "стрим");
    await page.shot("stage");
    assert.deepEqual((await page.called("watch")).map((w) => [w.endpoint, w.active]), [["lena-camera", true], ["kostya-screen", true]]);
    await page.click(".channel", "общий");
    await page.until(`window.mock.calls.filter(([n, a]) => n === "watch" && !a.active).length === 2`, "видео должно перестать качаться");
  },

  "звук: быстрая смена устройства и пресета": async (page, assert) => {
    await enter(page);
    // У микрофона и у наушников свои списки: до любого устройства два нажатия.
    await page.click("[title='Выбрать микрофон']");
    await page.shot("quick-input");
    assert.match(await page.text(".popover .devices .selected"), /Как в системе\s+Fifine USB Microphone/);
    await page.click(".popover .devices button", "Встроенный микрофон");
    await page.click(".popover .chips button", "Шумное место");
    await page.until(`window.mock.calls.some(([n]) => n === "update_settings")`);
    await page.until(`mock.state.settings.audio.input === "web" && mock.state.settings.audio.processing.noise === "maximum"`);
    assert.equal(await page.text(".popover .segments .selected"), "Максимум");
    await page.click(".popover-back");
    await page.click("[title='Выбрать наушники или колонки']");
    await page.shot("quick-output");
    assert.match(await page.text(".popover .devices .selected"), /Наушники Sony/);
    await page.click(".popover .devices button", "Как в системе");
    await page.until(`mock.state.settings.audio.output === null`);
  },

  "громкость: у каждого своя, а у стрима отдельная": async (page, assert) => {
    await enter(page);
    await page.click(".channel.voice", "Общий");
    await page.until(`document.querySelectorAll(".tile").length === 5`, "плитки");
    const turn = (where, index, value) => page.run(`(() => { const e = document.querySelectorAll("${where} .volume input")[${index}]; e.value = "${value}"; e.dispatchEvent(new Event("input", { bubbles: true })); })()`);
    const last = async () => { const [, a] = (await page.run(`window.mock.calls.filter(([n]) => n === "set_user_volume")`)).at(-1); return [a.userId, a.volume, a.stream]; };
    const rows = `[...document.querySelectorAll(".voice-person")]`;
    const kostya = await page.run(`${rows}.findIndex((e) => e.textContent.includes("Костя"))`);
    await page.run(`void ${rows}[${kostya}].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 200, clientY: 300 }))`);
    await page.until(`document.querySelectorAll(".context-menu .volume").length === 2`, "голос и стрим");
    await page.shot("person-volume");
    await turn(".context-menu", 0, 0.5);
    const [id] = await last();
    assert.deepEqual(await last(), [id, 0.5, false]);
    await turn(".context-menu", 1, 1.5);
    assert.deepEqual(await last(), [id, 1.5, true]);
    assert.ok(await page.run(`!!document.querySelector(".context-menu")`), "ползунок не закрывает меню");
    await page.click(".popover-back.over");
    await page.click("[title='Выбрать наушники или колонки']");
    await page.until(`document.querySelectorAll(".mixer .volume").length === 4`, "трое собеседников и стрим");
    await page.shot("mixer");
    assert.match(await page.text(".mixer"), /50 %[^]*150 %/);
    await page.click(".mixer .volume .icon-button");
    assert.equal((await last())[1], 0);
    await page.click(".mixer .volume .icon-button");
    assert.notEqual((await last())[1], 0, "возвращается прежняя громкость");
  },

  "стрим: на весь экран и со звуком": async (page, assert) => {
    await enter(page);
    await page.click(".channel.voice", "Общий");
    await page.until(`document.querySelectorAll(".tile").length === 5`, "плитки");
    await page.click(".tile [title='Увеличить']");
    const gap = await page.run(`(() => { const top = (e) => document.querySelector(e).getBoundingClientRect().top; return [top(".tile.focused") - top(".tiles"), document.querySelector(".tiles").scrollHeight - document.querySelector(".tiles").clientHeight]; })()`);
    assert.deepEqual(gap, [0, 0], "увеличенная плитка занимает всё место сверху");
    await page.shot("stage-focus");
    await page.click(".tile.focused [title='Увеличить']");
    await page.click(".tile.stream [title='На весь экран']");
    await page.until(`document.querySelector(".tile.full canvas")`, "стрим сам начинает показ");
    await page.until(`window.mock.calls.some(([n, a]) => n === "set_fullscreen" && a.on && a.wide)`);
    const box = await page.run(`(() => { const r = document.querySelector(".tile.full").getBoundingClientRect(); return [r.x, r.y, r.width === innerWidth, r.height === innerHeight]; })()`);
    assert.deepEqual(box, [0, 0, true, true]);
    await page.shot("stream-full");
    await page.key("body", "Escape");
    await page.until(`!document.querySelector(".tile.full")`, "Esc возвращает обратно");
    await page.until(`window.mock.calls.filter(([n, a]) => n === "set_fullscreen" && !a.on).length === 1`);
    await page.click("[aria-label='Начать стрим']");
    await page.until(`document.querySelector(".dialog .devices .selected")`, "источники");
    await page.shot("stream-dialog");
    if (!(await page.run(`document.querySelector(".dialog .switch").checked`))) await page.click(".dialog .switch");
    await page.click(".dialog form > button", "В эфир");
    await page.until(`window.mock.calls.some(([n, a]) => n === "start_screen" && a.systemAudio === "mon")`, "звук включён переключателем");
  },

  "эмодзи: из наборов Telegram в тексте и реакциях": async (page, assert) => {
    await enter(page);
    await page.run(`void mock.emit("new_message", mock.message(mock.people[1], "Смотри 🔥 и 🎉", 0, {
      entities: [{ offset: 7, length: 2, kind: { k: "emoji", v: "9007199254740993" } }, { offset: 12, length: 2, kind: { k: "emoji", v: "9007199254740999" } }],
      reactions: [{ emoji: "custom:9007199254740993", count: 3, mine: false }, { emoji: "👍", count: 1, mine: true }],
    }))`);
    const last = `[...document.querySelectorAll(".message")].at(-1)`;
    await page.until(`${last}.querySelectorAll(".custom-emoji canvas").length === 2`, "анимация в тексте и в реакции");
    await page.shot("custom-emoji");
    assert.equal(await page.run(`window.mock.calls.filter(([n]) => n === "custom_emoji").length`), 1, "спрошено одним запросом");
    assert.match(await page.run(`${last}.querySelector(".text").textContent`), /Смотри 🔥 и 🎉/);
    assert.equal(await page.run(`getComputedStyle(${last}.querySelectorAll(".text .custom-emoji > span")[1]).opacity`), "1", "удалённый показан обычным");
    await page.run(`void ${last}.querySelector(".reactions button").click()`);
    await page.until(`window.mock.calls.some(([n, a]) => n === "react" && a.emoji === "custom:9007199254740993")`);
  },

  "эмодзи: панель, поиск, подсказки и все реакции": async (page, assert) => {
    await enter(page);
    await page.click(".channel", "общий");
    await page.until(`document.querySelector(".composer textarea")`);
    const value = () => page.run(`document.querySelector(".composer textarea").value`);
    const type = (where, text) => page.run(`(() => { const e = document.querySelector("${where}"); e.value = ${JSON.stringify(text)}; e.dispatchEvent(new Event("input", { bubbles: true })); })()`);
    await type(".composer textarea", "привет мир");
    await page.run(`void document.querySelector(".composer textarea").setSelectionRange(6, 6)`);
    await page.click("[aria-label='Эмодзи и стикеры']");
    await page.until(`document.querySelectorAll(".emoji-cells button").length > 1800`, "все эмодзи");
    await page.shot("emoji-panel");
    await type(".emoji-search", "огонь");
    await page.until(`document.querySelector(".emoji-cells button")?.textContent === "🔥"`, "поиск по-русски");
    await page.click(".emoji-cells button");
    await page.click(".emoji-cells button");
    assert.equal(await value(), "привет🔥🔥 мир", "вставка там, где был курсор");
    await page.click(".popover-back");
    await page.click("[aria-label='Эмодзи и стикеры']");
    assert.match(await page.text(".emoji-grid h3"), /Недавние/);
    await page.click(".popover-back");
    await type(".composer textarea", "ура :огон");
    await page.until(`document.querySelector(".emoji-hints .selected")?.textContent.includes("🔥")`, "подсказка");
    await page.shot("emoji-hints");
    await page.key(".composer textarea", "Enter");
    assert.equal(await value(), "ура 🔥 ");
    assert.equal((await page.called("send_text")).length, 0, "Enter выбрал подсказку, а не отправил");
    await page.run(`void document.querySelector(".message [aria-label='Реакция']").click()`);
    await page.click("[title='Все реакции']");
    await page.until(`document.querySelectorAll(".all-reactions button").length === 73`);
    await page.shot("reactions-all");
    await page.click(".all-reactions button", "🦄");
    await page.until(`window.mock.calls.some(([n, a]) => n === "react" && a.emoji === "🦄")`);
  },

  "настройки: все вкладки, оверлей, горячая клавиша": async (page, assert) => {
    await enter(page);
    await page.click("[aria-label='Настройки']");
    for (const tab of ["Мой аккаунт", "Уведомления", "Конфиденциальность", "Настройки чатов", "Данные и память", "Устройства", "Звук и голос", "Стрим", "Клавиши", "Оверлей", "Система", "Плагины", "О программе"]) {
      await page.click(".settings nav button", tab);
      await page.shot(`settings-${tab}`);
    }
    await page.click(".settings nav button", "Оверлей");
    await page.click(".settings-page .switch");
    await page.until(`mock.state.settings.overlay.enabled`);
    await page.click(".settings nav button", "Клавиши");
    await page.click(".hotkey");
    await page.key(".hotkey", "k", { code: "KeyK", ctrlKey: true, altKey: true });
    await page.until(`mock.state.settings.hotkeys.mute === "Ctrl+Alt+K"`);
    await page.run(`void window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", code: "KeyK", ctrlKey: true, altKey: true }))`);
    await page.until(`mock.state.voice.muted`, "клавиша должна выключить микрофон");
  },

  "уведомления: разделы аккаунта, исключения, сброс, счётчик": async (page, assert) => {
    await enter(page);
    await page.until(`window.mock.calls.some(([n, a]) => n === "set_unread" && a.count === 134)`, "непрочитанные без заглушённых");
    await page.click("[aria-label='Настройки']");
    await page.click(".settings nav button", "Уведомления");
    await page.until(`document.querySelectorAll(".settings-page details").length === 3`, "разделы");
    const scope = (n) => `document.querySelectorAll(".settings-page details")[${n}]`;
    await page.run(`void (${scope(1)}.open = true)`);
    assert.match(await page.run(`${scope(1)}.innerText`), /Музыканты[^]*Без звука[^]*Заглушить отдельный чат/);
    await page.shot("settings-notify-scope");
    await page.run(`void ${scope(1)}.querySelectorAll(".switch")[1].click()`);
    await page.until(`mock.state.account.scopes[1].sound === true`);
    assert.equal(await page.run(`mock.state.account.scopes[1].enabled`), true, "остальное не меняется");
    await page.run(`(() => { const e = ${scope(0)}.querySelector("select"); e.value = "2"; e.dispatchEvent(new Event("change", { bubbles: true })); })()`);
    await page.until(`document.querySelector(".settings-page").textContent.includes("Исключений: 1") && ${scope(0)}.textContent.includes("Костя")`, "новое исключение");
    assert.deepEqual((await page.called("mute_chat")).at(-1), { chatId: 2, topicId: null, seconds: null });
    await page.run(`void [...${scope(0)}.querySelectorAll("button")].find((b) => b.textContent === "Убрать").click()`);
    await page.until(`!${scope(0)}.querySelector("details .link") && mock.state.account.scopes[0].exceptions.length === 0`);
    await page.click(".settings-page .switch");
    await page.until(`mock.state.settings.notifications.enabled === false`);
    await page.click(".settings-page .link.danger", "Сбросить");
    await page.click(".dialog .danger-button", "Сбросить");
    await page.until(`mock.state.account.scopes[1].exceptions.length === 0 && document.querySelector(".settings nav .selected")?.textContent.includes("Уведомления")`, "сброс и возврат в раздел");
  },

  "счётчики: числа у чатов выключаются, выделение остаётся": async (page, assert) => {
    await page.open();
    await page.until(`document.querySelector(".direct .badge") && document.querySelector(".home .badge")`, "числа есть");
    await page.click("[aria-label='Настройки']");
    await page.click(".settings nav button", "Уведомления");
    await page.click(".settings-page label.row", "Числа у чатов");
    await page.until(`mock.state.settings.notifications.counters === false`);
    await page.key("body", "Escape");
    await page.until(`!document.querySelector(".direct .badge, .home .badge")`, "чисел нет");
    assert.ok(await page.run(`!!document.querySelector(".direct.unread") && !!document.querySelector(".home.unread")`), "непрочитанное выделено");
    await page.shot("no-counters");
  },

  "приватность: исключения, сроки, сайты": async (page, assert) => {
    await enter(page);
    await page.click("[aria-label='Настройки']");
    await page.click(".settings nav button", "Конфиденциальность");
    await page.click(".settings-page button.link", "Исключения: 1");
    await page.until(`document.querySelector(".person")?.innerText.includes("Лена")`);
    await page.run(`(() => { const e = document.querySelectorAll(".inside select")[1]; e.value = "2"; e.dispatchEvent(new Event("change", { bubbles: true })); })()`);
    await page.until(`document.querySelectorAll(".person").length === 2`);
    await page.shot("settings-privacy-people");
    assert.deepEqual((await page.called("set_privacy_people")).at(-1), { topic: "last_seen", allow: [3], deny: [2] });
    await page.until(`document.querySelector(".settings-page").textContent.includes("Исключения: 2")`);
    const pick = (label, value) => page.run(`(() => { const row = [...document.querySelectorAll(".settings-page .row")].find((e) => e.textContent.includes(${JSON.stringify(label)})); const e = row.querySelector("select"); const text = e.selectedOptions[0].textContent; e.value = [...e.options].find((o) => o.textContent === ${JSON.stringify(value)}).value; e.dispatchEvent(new Event("change", { bubbles: true })); return text; })()`);
    assert.equal(await pick("Автоудаление", "Неделя"), "Никогда");
    assert.equal(await pick("Удалить мой аккаунт", "Год"), "18 месяцев");
    assert.deepEqual((await page.called("change_security")).map((c) => c.change), [{ k: "history_ttl", v: 604800 }, { k: "account_ttl", v: 365 }]);
    await page.click(".settings-page .link.danger", "Отключить");
    assert.deepEqual(await page.called("disconnect_site"), [{ id: "9007199254740995" }]);
    await page.click(".settings nav button", "Устройства");
    assert.equal(await pick("Завершать сеанс", "3 месяца"), "6 месяцев");
  },

  "память и прокси: очистка, папка, адрес до входа": async (page, assert) => {
    await enter(page);
    await page.click("[aria-label='Настройки']");
    await page.click(".settings nav button", "Данные и память");
    await page.until(`document.querySelector(".settings-page").textContent.includes("Всего 759.0 МБ")`);
    await page.click(".settings-page button", "Очистить");
    await page.until(`document.querySelector(".settings-page").textContent.includes("Всего 0 Б")`);
    await page.click(".settings-page button", "Выбрать");
    await page.until(`mock.state.settings.storage?.downloads === "/media/диск/Видео"`);
    await page.open("?auth=phone");
    await page.click(".login .link", "прокси");
    await page.type(".dialog input[placeholder^='например']", " 10.0.0.2 ");
    await page.type(".dialog input[inputmode='numeric']", "1080");
    await page.click(".dialog .switch");
    await page.shot("proxy");
    await page.click(".dialog button", "Сохранить");
    await page.until(`mock.state.settings.proxy?.host === "10.0.0.2"`);
    assert.deepEqual(await page.run(`mock.state.settings.proxy`), { enabled: true, host: "10.0.0.2", port: 1080, user: "", password: "" });
    await page.click(".login .link", "Прокси включён");
  },

  "темы: текст читается в каждой теме и цвете": async (page, assert) => {
    await enter(page);
    await page.click("[aria-label='Настройки']");
    await page.click(".settings nav button", "Настройки чатов");
    // Цвета считает сам браузер, поэтому проверяется то, что действительно видно.
    const pale = () => page.run(`(() => {
      const probe = document.body.appendChild(document.createElement("i"));
      const rgb = (value) => { probe.style.color = ""; probe.style.color = value; return getComputedStyle(probe).color.match(/[\\d.]+/g).slice(0, 3).map(Number); };
      const light = (value) => { const [r, g, b] = rgb(value).map((c) => { c /= 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
      const contrast = (a, b) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
      const pairs = [["--text", "--main"], ["--text", "--rail"], ["--text", "--side"], ["--text", "--bubble"], ["--text", "--own"], ["--text", "--hover"], ["--dim", "--main"], ["--dim", "--side"], ["--dim", "--rail"], ["--dim", "--bubble"], ["--own-dim", "--own"], ["--accent-ink", "--accent"], ["--accent", "--side"], ["--accent", "--bubble"], ["--accent", "--own"], ["--accent-text", "--bubble"], ["--accent-text", "--own"], ["--link", "--side"], ["--link", "--bubble"], ["--link", "--own"], ["--danger-ink", "--danger"], ["--danger", "--side"], ["--warn", "--side"]];
      const bad = pairs.map(([a, b]) => [a, b, contrast(\`var(\${a})\`, \`var(\${b})\`)]).filter(([, , c]) => c < 4.5);
      for (let hue = 0; hue < 360; hue += 30) for (const back of ["--main", "--bubble"]) { const c = contrast(\`hsl(\${hue} 62% var(--name-light))\`, \`var(\${back})\`); if (c < 3.8) bad.push([\`имя \${hue}\`, back, c]); }
      probe.remove();
      return bad.map(([a, b, c]) => \`\${a} на \${b}: \${c.toFixed(1)}\`);
    })()`);
    const found = {};
    for (const theme of ["Тёмная", "Чёрная", "Светлая"]) {
      await page.click(".settings-page .chips button", theme);
      for (const color of ["Бирюзовый", "Синий", "Фиолетовый", "Розовый", "Красный", "Оранжевый", "Зелёный"]) {
        await page.click(`.accents [aria-label='${color}']`);
        const bad = await pale();
        if (bad.length) found[`${theme}, ${color}`] = bad;
      }
      await page.shot(`theme-${theme}`);
    }
    assert.deepEqual(found, {});
    await page.until(`window.mock.calls.some(([n, a]) => n === "set_look" && a.light && !a.system && a.color === 0xffe4ecea)`, "рамка окна следует за темой");
    await page.click(".settings-page .chips button", "Как в системе");
    await page.click(".wallpapers button", "Сумерки");
    await page.until(`window.mock.calls.at(-1)[0] === "update_settings" && mock.state.settings.appearance.wallpaper === "dusk"`);
    assert.match(await page.run(`getComputedStyle(document.querySelector(".main .messages")).backgroundImage`), /gradient/);
  },

  "сообщения: двойное нажатие и фото по нажатию": async (page, assert) => {
    await enter(page);
    const twice = (selector) => page.run(`void document.querySelector(${JSON.stringify(selector)}).dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`);
    await twice(".main .message .text");
    await page.until(`window.mock.calls.some(([n]) => n === "react")`);
    assert.equal((await page.called("react"))[0].emoji, null, "свою реакцию двойное нажатие снимает");
    await twice(".main .message .author");
    assert.equal((await page.called("react")).length, 1, "у имени нажатие своё");
    await page.run(`void Object.assign(mock.state.settings, { appearance: { double_click: "reply" }, storage: { photos: "never" } })`);
    await page.click("[aria-label='Настройки']");
    await page.click(".settings nav button", "Настройки чатов");
    await page.run(`(() => { const e = [...document.querySelectorAll(".settings-page select")].at(-1); e.value = "1"; e.dispatchEvent(new Event("change", { bubbles: true })); })()`);
    await page.click(".settings nav button", "Данные и память");
    await page.run(`(() => { const row = [...document.querySelectorAll(".settings-page .row")].find((e) => e.textContent.includes("Загружать фото")); const e = row.querySelector("select"); e.value = "1"; e.dispatchEvent(new Event("change", { bubbles: true })); })()`);
    await page.click("[aria-label='Закрыть']");
    await twice(".main .message .text");
    await page.until(`!!document.querySelector(".composer").parentElement.innerText.includes("Всем привет")`, "ответ на сообщение");
    await page.click(".channel", "клипы");
    await page.until(`!!document.querySelector(".picture .later")`, "фото ждёт нажатия");
    await page.shot("photo-later");
    await page.click(".picture", "Загрузить");
    await page.until(`!!document.querySelector(".picture img") && !document.querySelector(".viewer")`);
  },

  "плагины: команда, панель, изоляция": async (page, assert) => {
    await enter(page);
    await page.type(".composer textarea", "/ro");
    await page.until(`document.querySelector(".suggestions")?.innerText.includes("/roll")`, "подсказка команды");
    await page.type(".composer textarea", "/roll 2d6+1");
    await page.key(".composer textarea", "Enter");
    await page.until(`window.mock.calls.some(([n]) => n === "send_text")`);
    assert.match((await page.called("send_text"))[0].content, /^🎲 2d6\+1: \*\*\d+\*\* \(\d \+ \d \+1\)$/);
    await page.click("[aria-label='Эфирное время']");
    await page.until(`!!document.querySelector("#plugin-dock.open iframe.shown")`);
    await page.click(".channel.voice", "Общий");
    await new Promise((resume) => setTimeout(resume, 1500));
    await page.shot("plugin-panel");
    const reachable = await page.run(`[...document.querySelectorAll("#plugin-dock iframe")].map((f) => f.contentDocument !== null)`);
    assert.deepEqual(reachable, [false, false], "фрейм плагина должен быть чужим для страницы");
  },

  "телефон: список и чат по очереди": async (page, assert) => {
    await page.open("", [390, 800]);
    await page.click(".rail-item:not(.home)");
    await page.until(`document.querySelectorAll(".channel").length > 3`);
    assert.notEqual(await page.run(`getComputedStyle(document.querySelector(".sidebar")).display`), "none");
    await page.shot("phone-list");
    await page.click(".channel", "клипы");
    await page.until(`document.querySelectorAll(".message").length > 5`);
    await page.shot("phone-chat");
    assert.equal(await page.run(`document.documentElement.scrollWidth`), 390);
    assert.equal(await page.run(`getComputedStyle(document.querySelector(".sidebar")).display`), "none");
    await page.click("[aria-label='Назад']");
    await page.until(`getComputedStyle(document.querySelector(".sidebar")).display !== "none"`);
  },

  "телефон: настройки списком, «назад» возвращает к нему": async (page, assert) => {
    await page.open("?phone", [390, 800]);
    await page.click("[aria-label='Настройки']");
    const shown = (selector) => page.run(`getComputedStyle(document.querySelector(${JSON.stringify(selector)})).display !== "none"`);
    const back = () => page.run(`!window.dispatchEvent(new CustomEvent("tgd-back", { cancelable: true }))`);
    assert.deepEqual([await shown(".settings nav"), await shown(".settings-page")], [true, false]);
    assert.doesNotMatch(await page.text(".settings nav"), /Клавиши|Система/);
    await page.shot("phone-settings");
    await page.click(".settings nav button", "Уведомления");
    await page.until(`document.querySelectorAll(".settings-page details").length === 3`);
    assert.deepEqual([await shown(".settings nav"), await shown(".settings-page")], [false, true]);
    await page.shot("phone-settings-notifications");
    assert.equal(await page.run(`document.documentElement.scrollWidth`), 390);
    assert.equal(await back(), true);
    await page.until(`getComputedStyle(document.querySelector(".settings nav")).display !== "none"`, "список разделов");
    await page.click(".settings nav button", "Настройки чатов");
    await page.shot("phone-settings-chats");
    await page.click("[aria-label='К разделам']");
    await page.until(`getComputedStyle(document.querySelector(".settings nav")).display !== "none"`);
    assert.equal(await back(), true);
    await page.until(`!document.querySelector(".dialog")`, "из списка — к чатам");
  },

  "телефон: кнопка «назад» закрывает верхнее и отпускает приложение": async (page, assert) => {
    await page.open("", [390, 780]);
    await page.click(".rail-item:not(.home)");
    await page.click(".channel", "клипы");
    await page.until(`!!document.querySelector(".message .picture")`);
    const back = () => page.run(`!window.dispatchEvent(new CustomEvent("tgd-back", { cancelable: true }))`);
    await page.click(".message .picture");
    await page.until(`!!document.querySelector(".viewer")`);
    assert.equal(await back(), true);
    await page.until(`!document.querySelector(".viewer")`);
    assert.equal(await page.run(`document.querySelector(".shell").classList.contains("detail")`), true);
    assert.equal(await back(), true);
    await page.until(`!document.querySelector(".shell").classList.contains("detail")`);
    await page.click(".split-arrow");
    await page.until(`!!document.querySelector(".popover")`);
    assert.equal(await back(), true, "сначала закрывается меню");
    await page.until(`!document.querySelector(".popover")`);
    assert.equal(await back(), false, "с пустого экрана сворачивается приложение");
  },

  "список серверов: прошлый виден сразу, свежий его сменяет": async (page, assert) => {
    await page.open("?known");
    const names = `[...document.querySelectorAll(".rail > .rail-item[title]")].filter((e) => !e.matches(".home, .add")).map((e) => e.title)`;
    await page.until(`(${names}).length === 2 && !document.querySelector(".spinner")`, "прошлый список");
    assert.equal(await page.run(`!!document.querySelector(".rail-item.unread:not(.home)")`), false);
    await page.run(`void mock.answer()`);
    await page.until(`(${names}).length === 3 && !!document.querySelector(".rail-item.unread:not(.home)")`, "свежий список");
  },

  "окно, открытое заново: всё то же, что в первом": async (page) => {
    await page.open("?window=main-1");
    await page.click(".rail-item:not(.home)");
    await page.until(`document.querySelectorAll(".message").length > 5`, "история чата");
    await page.until(`window.mock.calls.some(([n]) => /plugins/.test(n))`, "плагины");
  },

  "сообщение: удаляется только после вопроса": async (page, assert) => {
    await enter(page);
    const own = `[...document.querySelectorAll(".message")].filter((m) => m.querySelector("[aria-label='Удалить']"))`;
    await page.until(`${own}.length > 0`);
    const before = await page.run(`document.querySelectorAll(".message").length`);
    await page.run(`${own}[0].querySelector("[aria-label='Удалить']").click()`);
    await page.until(`!!document.querySelector("dialog, .dialog")`);
    await page.click("button", "Отмена");
    assert.equal(await page.run(`window.mock.calls.some(([n]) => n === "delete_message")`), false);
    await page.run(`${own}[0].querySelector("[aria-label='Удалить']").click()`);
    await page.click(".danger-button", "Удалить");
    await page.until(`window.mock.calls.some(([n]) => n === "delete_message")`);
    await page.until(`document.querySelectorAll(".message").length === ${before - 1}`);
  },

  "обновление: полоса появляется, предупреждает о звонке и ставит по кнопке": async (page, assert) => {
    await enter(page);
    assert.equal(await page.run(`!!document.querySelector(".update-bar")`), false);
    await page.run(`void mock.emit("update", { state: "downloading", version: "0.2.0" })`);
    await page.until(`document.querySelector(".update-bar")?.innerText.includes("Скачиваем версию 0.2.0")`);
    assert.equal(await page.run(`!!document.querySelector(".update-bar button")`), false);
    await page.run(`void mock.emit("update", { state: "ready", version: "0.2.0" })`);
    await page.until(`!!document.querySelector(".update-bar button")`);
    assert.doesNotMatch(await page.text(".update-bar"), /прервётся/);
    await page.click(".channel.voice", "Общий");
    await page.until(`document.querySelector(".update-bar").innerText.includes("Разговор прервётся")`);
    await page.shot("update");
    await page.click(".update-bar button", "Перезапустить");
    await page.until(`window.mock.calls.some(([n]) => n === "install_update")`);
    await page.click("[aria-label='Настройки']");
    await page.click(".settings nav button", "О программе");
    await page.until(`document.querySelector(".settings-page .update-bar")?.innerText.includes("Версия 0.2.0 готова")`);
    await page.shot("update-settings");
  },

  "меню: Esc закрывает только его, а не окно под ним": async (page, assert) => {
    await enter(page);
    assert.deepEqual(await page.run(`[...document.querySelectorAll(".rail-item:not(.home):not(.add)")].map((e) => [e.classList.contains("unread"), e.querySelector(".badge")?.innerText ?? null])`), [[true, null], [false, null], [true, "1"]]);
    const escape = () => page.run(`void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
    await page.click(".split-arrow");
    await page.until(`!!document.querySelector(".popover")`);
    await escape();
    await page.until(`!document.querySelector(".popover")`);
    await page.click("[aria-label='Настройки']");
    await page.until(`!!document.querySelector(".dialog")`);
    await escape();
    await page.until(`!document.querySelector(".dialog")`);
  },

  "отчёт: после сбоя предлагается сам, правится и открывается черновиком": async (page, assert) => {
    await page.open("?crashed");
    await page.click(".update-bar.crash button", "Сообщить");
    await page.until(`document.querySelector("textarea.technical")?.value.includes("Debian 13")`);
    assert.equal(await page.run(`!!document.querySelector(".update-bar.crash")`), false);
    await page.shot("report");
    await page.type(".dialog textarea", "Пропал звук & микрофон");
    await page.click(".dialog button", "Открыть черновик");
    await page.until(`window.mock.calls.some(([n]) => n === "plugin:opener|open_url")`);
    const { url } = (await page.called("plugin:opener|open_url"))[0];
    const link = new URL(url);
    assert.equal(link.origin + link.pathname, "https://github.com/BooperFlow/TgDisco/issues/new");
    assert.equal(link.searchParams.get("what"), "Пропал звук & микрофон");
    assert.match(link.searchParams.get("details"), /Debian 13[^]*запись 0/);
    assert.ok(url.length <= 7000, `ссылка слишком длинная: ${url.length}`);
  },

  "оверлей: говорящие подсвечены, фон прозрачный": async (page, assert) => {
    await page.open("?window=overlay", [260, 420]);
    await page.run(`void mock.setVoice({ status: "connected", participants: mock.people.slice(0, 4).map((user, i) => ({ user, me: i === 0, muted: i === 3, camera: null, screen: null })) })`);
    await page.run(`void mock.emit("speaking", [3])`);
    await page.until(`document.querySelector(".overlay-person.speaking")?.innerText.includes("Лена")`);
    await page.shot("overlay");
    assert.equal(await page.run(`document.querySelectorAll(".overlay-person").length`), 4);
    assert.equal(await page.run(`getComputedStyle(document.body).backgroundColor`), "rgba(0, 0, 0, 0)");
  },

  "звонок: вызов, разговор, стрим вместо камеры, конец": async (page, assert) => {
    await page.open();
    await page.click(".direct", "Костя");
    await page.click(".main-title [aria-label='Позвонить']");
    await page.until(`document.querySelector(".stage")?.innerText.includes("Вызываем")`, "экран вызова");
    assert.deepEqual(await page.called("start_call"), [{ userId: 2, camera: null }]);
    await page.run(`void mock.talk(2, "calling", { ringing: true })`);
    await page.until(`document.querySelector(".stage").innerText.includes("Ждём ответа")`);
    await page.shot("call-out");
    await page.run(`void mock.talk(2, "connected", { emojis: "🐢🎺🍋🚀" })`);
    await page.until(`document.querySelector(".call-key")?.innerText === "🐢🎺🍋🚀"`, "эмодзи ключа");
    assert.match(await page.text(".voice-bar"), /Идёт разговор/);
    assert.equal(await page.run(`document.querySelectorAll(".tile").length`), 2);
    // Собеседник показывает экран: его можно смотреть так же, как в канале.
    await page.run(`void mock.setVoice({ participants: [mock.person(mock.people[0]), mock.person(mock.people[1], { screen: { endpoint: "direct-screen", paused: false } })] })`);
    await page.click(".watch");
    await page.until(`window.mock.calls.some(([n, a]) => n === "watch" && a.endpoint === "direct-screen" && a.active)`);
    await page.until(`!!document.querySelector(".tile.stream canvas")`, "видео стрима");
    await page.shot("call-stream");
    // Чат во время разговора открывается, и из него есть дорога назад.
    await page.click(".direct", "Костя");
    await page.click(".return-call");
    await page.until(`!!document.querySelector(".controls")`);
    await page.click(".controls [aria-label='Завершить звонок']");
    await page.until(`document.querySelector(".chat-name")?.innerText.includes("Костя")`, "после звонка виден чат");
    assert.equal(await page.run(`!!document.querySelector(".voice-bar")`), false);
  },

  "звонок: входящий виден поверх всего, можно ответить с видео или отклонить": async (page, assert) => {
    await enter(page);
    await page.run(`void mock.ring({ user: mock.people[2], video: true })`);
    await page.until(`document.querySelector(".ringing")?.innerText.includes("Лена Ветрова")`);
    assert.match(await page.text(".ringing"), /с видео/);
    await page.shot("call-in");
    await page.click(".ringing [aria-label='Отклонить']");
    await page.until(`!document.querySelector(".ringing")`);
    assert.equal((await page.called("decline_call")).length, 1);
    await page.run(`void mock.ring({ user: mock.people[2], video: false })`);
    await page.click(".ringing [aria-label='Ответить с видео']");
    await page.until(`!!document.querySelector(".stage")`, "разговор открылся сам");
    assert.deepEqual(await page.called("answer_call"), [{ camera: "c" }]);
    assert.equal(await page.run(`!!document.querySelector(".ringing")`), false);
  },

  "звонок: на телефоне всё умещается, ботам не позвонить": async (page, assert) => {
    await page.open("?phone", [390, 780]);
    await page.click(".direct", "Марат");
    await page.until(`document.querySelector(".chat-name")?.innerText.includes("Марат")`);
    await page.shot("call-chat-phone");
    await page.run(`void mock.talk(4, "connected", { emojis: "🐢🎺🍋🚀" })`);
    await page.until(`!!document.querySelector(".controls")`);
    const wide = await page.run(`[...document.querySelectorAll(".controls, .main-title")].every((e) => e.scrollWidth <= innerWidth)`);
    assert.equal(wide, true);
    await page.run(`void mock.ring({ user: mock.people[2], video: true })`);
    await page.until(`!!document.querySelector(".ringing")`);
    await page.shot("call-phone");
    await enter(page);
    await page.run(`void [...document.querySelectorAll(".members .member")].find((e) => e.innerText.includes("Музбот")).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 900, clientY: 200 }))`);
    await page.until(`!!document.querySelector(".context-menu")`);
    assert.doesNotMatch(await page.text(".context-menu"), /Позвонить/);
  },

  "личка: время посещения свежее и стареет само": async (page, assert) => {
    await page.open();
    await page.click(".direct", "Марат");
    await page.until(`window.mock.calls.some(([n, a]) => n === "refresh_seen" && a.userId === 4)`, "спросили у Telegram");
    const minutes = (n) => page.run(`void mock.emit("user_status", { user_id: 4, seen: { k: "at", v: Math.floor(Date.now() / 1000) - ${n} * 60 } })`);
    await minutes(3);
    await page.until(`document.querySelector(".chat-name small")?.innerText === "был(а) 3 минуты назад"`);
    await page.run(`void mock.emit("user_status", { user_id: 4, seen: { k: "online" } })`);
    await page.until(`document.querySelector(".chat-name small.accent")?.innerText === "в сети"`);
    await page.until(`[...document.querySelectorAll(".direct")].find((e) => e.innerText.includes("Марат")).querySelector(".with-status.online")`);
    await minutes(0);
    await page.until(`document.querySelector(".chat-name small")?.innerText === "был(а) только что" && !document.querySelector(".chat-name small.accent")`);
  },

  "каналы: переименование текстового и голосового": async (page, assert) => {
    await enter(page);
    const menu = (name) => page.run(`void [...document.querySelectorAll(".channel")].find((e) => e.innerText.includes(${JSON.stringify(name)})).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 200, clientY: 200 }))`);
    await menu("общий");
    await page.click(".context-menu button", "Переименовать");
    await page.until(`document.querySelector(".dialog input")?.value === "общий"`);
    assert.equal(await page.run(`document.querySelector(".dialog form > button").disabled`), true, "имя то же самое");
    await page.type(".dialog input", "болталка");
    await page.shot("rename");
    await page.click(".dialog form > button", "Сохранить");
    await page.until(`document.querySelector(".chat-name")?.innerText.includes("болталка")`, "и в заголовке открытого чата");
    await page.until(`document.querySelector(".sidebar").innerText.includes("болталка")`);
    await menu("Музыка");
    await page.click(".context-menu button", "Переименовать");
    await page.type(".dialog input", "Кино");
    await page.click(".dialog form > button", "Сохранить");
    await page.until(`document.querySelector(".sidebar").innerText.includes("Кино")`);
    assert.deepEqual(await page.called("rename_channel"), [
      { serverId: -1001, topicId: 1, voice: false, name: "болталка" },
      { serverId: -1001, topicId: 20, voice: true, name: "Кино" },
    ]);
  },

  "чат: вставленное фото показывается до отправки, с подписью": async (page, assert) => {
    await enter(page);
    const paste = (selector, name, color, type = "image/png") => page.run(`(async () => {
      const canvas = Object.assign(document.createElement("canvas"), { width: 640, height: 360 });
      const paint = canvas.getContext("2d"); paint.fillStyle = "${color}"; paint.fillRect(0, 0, 640, 360);
      const blob = await new Promise((done) => canvas.toBlob(done, "image/png"));
      const data = new DataTransfer(); data.items.add(new File([blob], "${name}", { type: "${type}" }));
      // У настоящего ClipboardEvent, созданного скриптом, Firefox файлы не отдаёт.
      const event = new Event("paste", { bubbles: true, cancelable: true });
      Object.defineProperty(event, "clipboardData", { value: data });
      document.querySelector("${selector}").dispatchEvent(event);
    })()`);
    await page.type(".composer textarea", "смотрите");
    await paste(".composer textarea", "закат.png", "tomato");
    await page.until(`document.querySelector(".outgoing img")?.naturalWidth === 640`, "предпросмотр");
    assert.equal(await page.run(`document.querySelector(".dialog textarea").value`), "смотрите");
    assert.equal((await page.called("send_file")).length, 0, "без подтверждения ничего не ушло");
    await page.until(`document.activeElement === document.querySelector(".dialog textarea")`, "можно сразу писать подпись");
    await page.shot("photo-preview");
    // Передумали: фото не уходит, а текст остаётся.
    await page.click(".dialog .buttons button", "Отмена");
    await page.until(`!document.querySelector(".dialog")`);
    assert.equal(await page.run(`document.querySelector(".composer textarea").value`), "смотрите");
    // Вставили не то — вторая вставка заменяет первую.
    await paste(".composer textarea", "не то.png", "gray");
    await page.until(`document.querySelector(".outgoing small")?.innerText.includes("не то.png")`);
    await paste(".dialog textarea", "море.png", "steelblue");
    await page.until(`document.querySelector(".outgoing small")?.innerText.includes("море.png")`);
    await page.until(`document.querySelector(".outgoing img")?.naturalWidth === 640`, "новый предпросмотр");
    await page.type(".dialog textarea", "море!");
    await page.key(".dialog textarea", "Enter");
    await page.until(`window.mock.calls.some(([n]) => n === "send_file")`);
    const [sent, ...rest] = await page.called("send_file");
    assert.equal(rest.length, 0);
    assert.equal(decodeURIComponent(sent.headers["x-name"]), "море.png");
    assert.equal(decodeURIComponent(sent.headers["x-caption"]), "море!");
    assert.equal(sent.headers["x-plain"], "false");
    assert.ok(sent.size > 100);
    await page.until(`!document.querySelector(".dialog") && document.querySelector(".composer textarea").value === ""`);
    // То, что картинкой не откроется, всё равно можно отправить.
    await paste(".composer textarea", "архив.zip", "gray", "application/zip");
    await page.until(`!!document.querySelector(".outgoing > .glyph")`);
    assert.doesNotMatch(await page.text(".dialog"), /Без сжатия/);
  },
};
