// Поддельный бэкенд: позволяет смотреть интерфейс в обычном браузере, без Telegram и Tauri.
(() => {
  const user = (id, name, more = {}) => ({ id, name, username: null, online: false, bot: false, avatar: null, ...more });
  const me = user(1, "Аня Морозова", { username: "anya", online: true });
  const people = [
    me,
    user(2, "Костя", { online: true, username: "kostya" }),
    user(3, "Лена Ветрова", { online: true }),
    user(4, "Марат"),
    user(5, "Музбот", { bot: true, online: true }),
  ];
  const now = Math.floor(Date.now() / 1000);
  let lastId = 100;
  const message = (author, text, ago, more = {}) => ({
    id: ++lastId, chat_id: -1001, topic_id: null, author, text, entities: [], date: now - ago,
    edited: false, outgoing: author.id === 1, reply_to: null, attachment: null, reactions: [], service: false, ...more,
  });
  const history = [
    message(people[3], "создаёт канал «общий»", 90000, { service: true }),
    message(people[1], "Всем привет! Сегодня в 20:00 играем?", 7200, { reactions: [{ emoji: "👍", count: 3, mine: true }, { emoji: "🔥", count: 1, mine: false }] }),
    message(people[1], "Я поднял голосовой канал, залетайте", 7180),
    message(people[2], "Буду! Только cargo build --release дособерётся", 3600, { entities: [{ offset: 13, length: 21, kind: { k: "code" } }] }),
    message(me, "Я тоже. Правила тут: https://example.com/rules", 1800, { edited: true, entities: [{ offset: 21, length: 25, kind: { k: "link", v: "" } }] }),
    message(people[2], "ок", 1500, { reply_to: { id: 105, author: "Аня Морозова", text: "Я тоже. Правила тут" } }),
    message(people[4], "", 1200, { attachment: { kind: "photo", name: "photo.jpg", mime: "image/svg+xml", size: 120000, width: 640, height: 360, key: "photo" } }),
    message(people[2], "", 1100, { attachment: { kind: "file", name: "mods-1.20.zip", mime: "application/zip", size: 48234567, width: null, height: null, key: "zip" } }),
    message(people[1], "🔥", 60),
  ];
  const processing = {
    input_gain_db: 0, echo_cancellation: true, noise: "neural", high_pass_hz: 80, gate: false, gate_auto: true,
    gate_threshold_db: -45, auto_gain: true, compressor: false, bass_db: 0, presence_db: 0, treble_db: 0,
  };
  const manifest = (id, name, more) => ({ id, name, version: "1.0.0", author: "TgDisco", description: "", permissions: [], hosts: [], main: null, style: null, panel: false, ...more });
  const state = {
    settings: {
      audio: { input: null, output: "hp", output_volume: 1, processing, custom_presets: [{ name: "Мой микрофон", processing: { ...processing, bass_db: 3 } }], push_to_talk: false },
      hotkeys: { mute: "Ctrl+Shift+M", deafen: "Ctrl+Shift+D", push_to_talk: "", overlay: "Ctrl+Shift+O" },
      stream: "p720_f30", user_volumes: {}, overlay: { enabled: false, corner: "top_left", opacity: 0.85, speaking_only: false }, plugins: {}, auto_update: true,
    },
    update: { state: "none" },
    voice: { status: "idle", server_id: null, topic_id: null, room_id: null, channel_name: "", muted: false, deafened: false, muted_by_admin: false, camera: false, screen: false, participants: [] },
    plugins: [
      { manifest: manifest("dice", "Кубики", { main: "main.js", description: "Команда /roll бросает кубики" }), enabled: true, needs_approval: false, style: null },
      { manifest: manifest("airtime", "Эфирное время", { main: "main.js", panel: true, permissions: ["voice.read"], description: "Кто сколько говорит" }), enabled: true, needs_approval: false, style: null },
      { manifest: manifest("theme-sunset", "Тема «Закат»", { style: "theme.css", description: "Тёплые цвета" }), enabled: false, needs_approval: false, style: null },
    ],
  };
  const auth = new URLSearchParams(location.search).get("auth");
  const handlers = [];
  const emit = (type, data) => handlers.forEach((handler) => handler({ payload: { type, data } }));
  const setVoice = (change) => emit("voice", structuredClone(Object.assign(state.voice, change)));

  const frame = (key, after, maxWidth) => {
    const [w, h] = [320, 180];
    const number = after + 1;
    const data = new Uint8Array(16 + w * h + 2 * (w / 2) * (h / 2));
    new Uint32Array(data.buffer, 0, 4).set([number, w, h, 0]);
    // Полосы SMPTE: по ним видно и цвет, и перевёрнутую картинку.
    const bars = [[180, 128, 128], [168, 44, 136], [145, 147, 44], [133, 63, 52], [63, 193, 204], [51, 109, 212], [28, 212, 120]];
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) data[16 + y * w + x] = y < 20 ? 235 : bars[Math.floor((x * 7) / w)][0];
    for (let y = 0; y < h / 2; y++) for (let x = 0; x < w / 2; x++) {
      const bar = bars[Math.floor((x * 14) / w)];
      data[16 + w * h + (y * w) / 2 + x] = y < 10 ? 128 : bar[1];
      data[16 + w * h + (w * h) / 4 + (y * w) / 2 + x] = y < 10 ? 128 : bar[2];
    }
    return data.buffer;
  };

  const calls = [];
  const commands = {
    platform: () => ({ os: "linux", mobile: false, version: "0.1.0", global_hotkeys: false, overlay_on_top: false, has_builtin_api: false, crashed: new URLSearchParams(location.search).has("crashed") }),
    settings: () => state.settings,
    update_settings: ({ settings }) => void (state.settings = settings),
    auth_state: () => (auth === "api" ? { step: "need_api" } : auth === "phone" ? { step: "need_phone" } : { step: "ready", me }),
    voice_state: () => state.voice,
    update_state: () => state.update,
    check_update: () => state.update,
    install_update: () => null,
    report: () => "TgDisco 0.1.0 (x86_64, релиз)\nСистема: Debian 13\n\nЖурнал, новое сверху:\n" + Array.from({ length: 200 }, (_, i) => `[${i} с] WARN tgd_audio: запись ${i}`).join("\n"),
    devices: () => ({
      inputs: [{ id: "usb", name: "Fifine USB Microphone", is_default: true }, { id: "web", name: "Встроенный микрофон", is_default: false }],
      outputs: [{ id: "hp", name: "Наушники Sony WH-1000XM4", is_default: false }, { id: "spk", name: "Колонки", is_default: true }],
      loopbacks: [{ id: "mon", name: "Звук системы", is_default: true }],
    }),
    overview: () => ({
      servers: [
        { id: -1001, title: "Вечерние катки", avatar: null, unread: 4, mentions: 0, forum: true, can_manage: true, call_active: true },
        { id: -1002, title: "Rust по-русски", avatar: null, unread: 128, mentions: 1, forum: true, can_manage: false, call_active: false },
      ],
      directs: [
        { id: 2, user: people[1], unread: 2, last_message: "скинь ссылку" },
        { id: 4, user: people[3], unread: 0, last_message: "Фото" },
      ],
    }),
    // Telegram отдаёт новую тему в списке не сразу: первый запрос после создания её не видит.
    create_channel: ({ name }) => {
      state.fresh = { name, lists: 0 };
      return 40;
    },
    channels: ({ serverId }) => ({
      text: [["общий", 1, 0], ["клипы", 7, 4], ["правила", 9, 0], ...(state.fresh && state.fresh.lists++ > 0 ? [[state.fresh.name, 40, 0]] : [])].map(([name, topic_id, unread]) => ({ server_id: serverId, topic_id, name, unread, mentions: 0, closed: name === "правила" })),
      voice: [["Общий", null, -1001], ["Музыка", 20, -1005], ["АФК", 21, null]].map(([name, topic_id, room_id]) => ({ server_id: serverId, topic_id, name, room_id, active: false, participants: [] })),
    }),
    voice_presence: ({ rooms }) => rooms.map((room_id) => ({ room_id, active: room_id === -1005, users: room_id === -1005 ? [people[3], people[4]] : [] })),
    members: () => people,
    history: ({ chatId, topicId, before }) => (before ? [] : history.map((m) => ({ ...m, chat_id: chatId, topic_id: topicId }))),
    send_text: ({ chatId, topicId, content }) => message(me, content, 0, { chat_id: chatId, topic_id: topicId }),
    media: ({ key }) => new TextEncoder().encode(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360"><rect width="640" height="360" fill="#35606b"/><circle cx="480" cy="110" r="46" fill="#ffd27a"/><path d="M0 360L200 150 330 280 430 200 640 360z" fill="#17343c"/></svg>`),
    join_voice: ({ serverId, topicId, name }) => {
      setVoice({ status: "connecting", server_id: serverId, topic_id: topicId, room_id: -1001, channel_name: name });
      const person = (user, more = {}) => ({ user, me: user.id === 1, muted: false, camera: null, screen: null, ...more });
      setVoice({
        status: "connected",
        participants: [person(me), person(people[1], { screen: { endpoint: "kostya-screen", paused: false } }), person(people[2], { camera: { endpoint: "lena-camera", paused: false } }), person(people[3], { muted: true })],
      });
      emit("speaking", [2]);
    },
    leave_voice: () => setVoice({ status: "idle", server_id: null, topic_id: null, participants: [] }),
    set_muted: ({ muted }) => setVoice({ muted }),
    set_deafened: ({ deafened }) => setVoice({ deafened, muted: deafened }),
    video_sources: () => ({ screens: [{ id: "s", name: "Экран 1 — 2560×1440" }, { id: "w", name: "Окно: Minecraft" }], cameras: [{ id: "c", name: "Веб-камера" }] }),
    video_frame: ({ key, after, maxWidth }) => frame(key, after, maxWidth),
    plugins: () => state.plugins,
    qr_login: () => '<svg xmlns="http://www.w3.org/2000/svg" width="220" height="220"><rect width="220" height="220" fill="#ccc"/></svg>',
    plugin_call: () => null,
  };
  window.__TAURI__ = {
    core: {
      convertFileSrc: () => "/plugin/",
      invoke: async (name, args) => {
        calls.push([name, args]);
        return structuredClone(commands[name]?.(args ?? {}) ?? null);
      },
    },
    event: { listen: async (_, handler) => handlers.push(handler) },
  };
  const label = new URLSearchParams(location.search).get("window") ?? "main";
  window.__TAURI_INTERNALS__ = { metadata: { currentWindow: { label } } };
  window.mock = { ready: () => handlers.length > 0, calls, emit, state, people, setVoice, message };
})();
