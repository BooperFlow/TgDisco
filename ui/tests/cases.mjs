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
    const gap = await page.run(`(() => { const l = document.querySelector(".messages"); return l.scrollHeight - l.scrollTop - l.clientHeight; })()`);
    assert.ok(gap < 5, `лента не прокручена вниз: ${gap}`);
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
    await page.click(".split-arrow");
    await page.shot("quick-input");
    await page.click(".popover .devices button", "Встроенный");
    await page.click(".popover .chips button", "Шумное место");
    await page.until(`window.mock.calls.some(([n]) => n === "update_settings")`);
    await page.until(`mock.state.settings.audio.input === "web" && mock.state.settings.audio.processing.noise === "maximum"`);
    assert.equal(await page.text(".popover .segments .selected"), "Максимум");
  },

  "настройки: все вкладки, оверлей, горячая клавиша": async (page, assert) => {
    await enter(page);
    await page.click("[aria-label='Настройки']");
    for (const tab of ["Голос", "Стрим", "Клавиши", "Оверлей", "Плагины", "Аккаунт"]) {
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

  "телефон: кнопка «назад» закрывает верхнее и отпускает приложение": async (page, assert) => {
    await page.open("", [390, 780]);
    await page.click(".rail-item:not(.home)");
    await page.click(".channel", "клипы");
    await page.until(`!!document.querySelector(".message .picture")`);
    const back = () => page.run(`!window.dispatchEvent(new CustomEvent("tgd-back", { cancelable: true }))`);
    await page.click(".message .picture");
    await page.until(`!!document.querySelector(".dialog-back")`);
    assert.equal(await back(), true);
    await page.until(`!document.querySelector(".dialog-back")`);
    assert.equal(await page.run(`document.querySelector(".shell").classList.contains("detail")`), true);
    assert.equal(await back(), true);
    await page.until(`!document.querySelector(".shell").classList.contains("detail")`);
    await page.click("[title='Куда выводить звук']");
    await page.until(`!!document.querySelector(".popover")`);
    assert.equal(await back(), true, "сначала закрывается меню");
    await page.until(`!document.querySelector(".popover")`);
    assert.equal(await back(), false, "с пустого экрана сворачивается приложение");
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
  },

  "меню: Esc закрывает только его, а не окно под ним": async (page, assert) => {
    await enter(page);
    assert.deepEqual(await page.run(`[...document.querySelectorAll(".rail-item:not(.home):not(.add)")].map((e) => [e.classList.contains("unread"), e.querySelector(".badge")?.innerText ?? null])`), [[true, null], [true, "1"]]);
    const escape = () => page.run(`void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
    await page.click("[title='Микрофон и шумодав']");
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
};
