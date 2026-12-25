// Поддельный бэкенд: позволяет смотреть интерфейс в обычном браузере, без Telegram и Tauri.
(() => {
  const online = { k: "online" };
  const user = (id, name, more = {}) => ({ id, name, username: null, seen: { k: "recently" }, bot: false, avatar: null, ...more });
  const me = user(1, "Аня Морозова", { username: "anya", seen: online });
  const people = [
    me,
    user(2, "Костя", { seen: online, username: "kostya" }),
    user(3, "Лена Ветрова", { seen: online }),
    user(4, "Марат"),
    user(5, "Музбот", { bot: true, seen: online }),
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
    message(people[1], "", 900, { attachment: { kind: "voice", name: "voice.ogg", mime: "audio/wav", size: 9000, width: null, height: null, duration: 2, waveform: Array.from({ length: 100 }, (_, i) => Math.round(15 + 15 * Math.sin(i / 5))), unheard: true, key: "voice" } }),
    message(me, "", 850, { attachment: { kind: "video", name: "clip.mp4", mime: "video/mp4", size: 5200000, width: 1280, height: 720, duration: 75, preview: "frame", key: "clip" } }),
    message(people[3], "", 800, { attachment: { kind: "sticker", name: "🐱", mime: "application/x-tgsticker", size: 9000, width: 180, height: 180, key: "tgs" } }),
    message(people[3], "", 790, { attachment: { kind: "sticker", name: "🦊", mime: "application/x-tgsticker", size: 9000, width: 180, height: 180, key: "broken-tgs" } }),
    message(people[1], "🔥", 60),
  ];
  // Секунда тона в WAV и простейшая анимация: настоящие форматы, но без чужих файлов.
  const tone = () => {
    const rate = 8000, count = rate * 2;
    const view = new DataView(new ArrayBuffer(44 + count * 2));
    const text = (at, value) => [...value].forEach((c, i) => view.setUint8(at + i, c.charCodeAt(0)));
    text(0, "RIFF"); view.setUint32(4, 36 + count * 2, true); text(8, "WAVEfmt "); view.setUint32(16, 16, true);
    view.setUint16(20, 1, true); view.setUint16(22, 1, true); view.setUint32(24, rate, true); view.setUint32(28, rate * 2, true);
    view.setUint16(32, 2, true); view.setUint16(34, 16, true); text(36, "data"); view.setUint32(40, count * 2, true);
    for (let i = 0; i < count; i++) view.setInt16(44 + i * 2, Math.sin(i / 4) * 3000, true);
    return new Uint8Array(view.buffer);
  };
  const lottie = async () => {
    const still = (k) => ({ a: 0, k });
    const animation = {
      v: "5.5.2", tgs: 1, fr: 30, ip: 0, op: 60, w: 512, h: 512, ddd: 0, assets: [],
      layers: [{ ddd: 0, ind: 1, ty: 4, sr: 1, ip: 0, op: 60, st: 0, bm: 0,
        ks: { o: still(100), r: { a: 1, k: [{ t: 0, s: [0], i: { x: [0.8], y: [0.8] }, o: { x: [0.2], y: [0.2] } }, { t: 60, s: [360] }] }, p: still([256, 256, 0]), a: still([0, 0, 0]), s: still([100, 100, 100]) },
        shapes: [{ ty: "gr", it: [
          { ty: "rc", d: 1, s: still([300, 300]), p: still([0, 0]), r: still(40) },
          { ty: "fl", c: still([1, 0.6, 0.1, 1]), o: still(100), r: 1 },
          { ty: "tr", p: still([0, 0]), a: still([0, 0]), s: still([100, 100]), r: still(0), o: still(100) },
        ] }] }],
    };
    const packed = new Blob([JSON.stringify(animation)]).stream().pipeThrough(new CompressionStream("gzip"));
    return new Uint8Array(await new Response(packed).arrayBuffer());
  };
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
      notifications: { enabled: true, preview: true, sound: true, background: true },
    },
    update: { state: "none" },
    cache: { media: 734003200, avatars: 9437184, stickers: 52428800 },
    account: {
      contact_joined: true,
      scopes: [
        { scope: "people", enabled: true, preview: true, sound: true, exceptions: [] },
        { scope: "groups", enabled: true, preview: true, sound: false, exceptions: [{ chat_id: -1004, name: "Музыканты", muted: true }] },
        { scope: "channels", enabled: false, preview: true, sound: true, exceptions: [] },
      ],
    },
    voice: { status: "idle", server_id: null, topic_id: null, room_id: null, channel_name: "", muted: false, deafened: false, muted_by_admin: false, camera: false, screen: false, participants: [], direct: null },
    plugins: [
      { manifest: manifest("dice", "Кубики", { main: "main.js", description: "Команда /roll бросает кубики" }), enabled: true, needs_approval: false, style: null },
      { manifest: manifest("airtime", "Эфирное время", { main: "main.js", panel: true, permissions: ["voice.read"], description: "Кто сколько говорит" }), enabled: true, needs_approval: false, style: null },
      { manifest: manifest("theme-sunset", "Тема «Закат»", { style: "theme.css", description: "Тёплые цвета" }), enabled: false, needs_approval: false, style: null },
    ],
  };
  const params = new URLSearchParams(location.search);
  const auth = params.get("auth");
  const handlers = [];
  const emit = (type, data) => handlers.forEach((handler) => handler({ payload: { type, data } }));
  const setPlayer = (player) => {
    state.player = player;
    void emit("player", player);
  };
  const setVoice = (change) => emit("voice", structuredClone(Object.assign(state.voice, change)));

  const person = (user, more = {}) => ({ user, me: user.id === 1, muted: false, camera: null, screen: null, ...more });
  const talk = (id, status, direct = {}) => {
    const user = people.find((one) => one.id === id);
    setVoice({ status, channel_name: user.name, participants: [person(me), person(user)], direct: { user, ringing: false, emojis: "", ...direct } });
  };
  const ring = (call) => emit("incoming_call", (state.ringing = call));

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
  const chats = () => ({
    servers: [
      { id: -1001, title: "Вечерние катки", avatar: null, unread: 4, mentions: 0, forum: true, can_manage: true, call_active: true },
      { id: -1003, title: "Старый клан", avatar: null, unread: 0, mentions: 0, forum: false, can_manage: false, call_active: false, archived: true },
      { id: -1004, title: "Музыканты", avatar: null, unread: 0, mentions: 0, forum: false, can_manage: false, call_active: false, muted: true },
      { id: -1002, title: "Rust по-русски", avatar: null, unread: 128, mentions: 1, forum: true, can_manage: false, call_active: false },
    ],
    directs: [
      { id: 2, user: people[1], unread: 2, last_message: "скинь ссылку", last_id: 5 },
      { id: 4, user: people[3], unread: 0, last_message: "Фото", last_id: 5 },
    ],
  });
  const commands = {
    platform: () => ({ os: params.has("phone") ? "android" : "linux", mobile: params.has("phone"), version: "0.1.0", global_hotkeys: false, overlay_on_top: false, tray: !params.has("notray"), has_builtin_api: false, crashed: params.has("crashed") }),
    settings: () => state.settings,
    update_settings: ({ settings }) => void (state.settings = settings),
    linked: () => !params.has("nolink"),
    auth_state: () => (auth === "api" ? { step: "need_api" } : auth === "phone" ? { step: "need_phone" } : { step: "ready", me }),
    voice_state: () => state.voice,
    update_state: () => state.update,
    check_update: () => state.update,
    install_update: () => null,
    background_allowed: () => true,
    player_state: () => state.player ?? null,
    player_play: ({ tracks, speed }) => setPlayer({ ...tracks[0], playing: true, loading: false, position: 0.5, length: 2, speed }),
    player_control: ({ action, value }) => setPlayer(action === "stop" ? null : { ...state.player, ...{ toggle: { playing: !state.player.playing }, pause: { playing: false }, seek: { position: value }, speed: { speed: value } }[action] }),
    player_video: () => null,
    report: () => "TgDisco 0.1.0 (x86_64, релиз)\nСистема: Debian 13\n\nЖурнал, новое сверху:\n" + Array.from({ length: 200 }, (_, i) => `[${i} с] WARN tgd_audio: запись ${i}`).join("\n"),
    devices: () => ({
      inputs: [{ id: "usb", name: "Fifine USB Microphone", is_default: true }, { id: "web", name: "Встроенный микрофон", is_default: false }],
      outputs: [{ id: "hp", name: "Наушники Sony WH-1000XM4", is_default: false }, { id: "spk", name: "Колонки", is_default: true }],
      loopbacks: [{ id: "mon", name: "Звук системы", is_default: true }],
    }),
    known_overview: () => {
      if (!params.has("known")) return null;
      const { servers, directs } = chats();
      return { servers: servers.slice(0, 3).map((s) => ({ ...s, unread: 0 })), directs };
    },
    overview: async () => {
      if (params.has("known")) await new Promise((resume) => (window.mock.answer = resume));
      return chats();
    },
    // Telegram отдаёт новую тему в списке не сразу: первый запрос после создания её не видит.
    create_channel: ({ name }) => {
      state.fresh = { name, lists: 0 };
      return 40;
    },
    channels: ({ serverId }) => ({
      text: [["общий", 1, 0], ["клипы", 7, 4], ["правила", 9, 0], ...(state.fresh && state.fresh.lists++ > 0 ? [[state.fresh.name, 40, 0]] : [])].map(([name, topic_id, unread]) => ({ server_id: serverId, topic_id, name: state.renamed?.[topic_id] ?? name, unread, mentions: 0, closed: name === "правила" })),
      voice: [["Общий", null, -1001], ["Музыка", 20, -1005], ["АФК", 21, null]].map(([name, topic_id, room_id]) => ({ server_id: serverId, topic_id, name: state.renamed?.[topic_id] ?? name, room_id, active: false, participants: [] })),
    }),
    voice_presence: ({ rooms }) => rooms.map((room_id) => ({ room_id, active: room_id === -1005, users: room_id === -1005 ? [people[3], people[4]] : [] })),
    members: () => people,
    history: ({ chatId, topicId, before }) => (before ? [] : history.map((m) => ({ ...m, chat_id: chatId, topic_id: topicId }))),
    send_text: ({ chatId, topicId, content }) => message(me, content, 0, { chat_id: chatId, topic_id: topicId }),
    media: ({ key }) => key === "voice" ? tone() : key === "tgs" || key.startsWith("emoji:") ? lottie() : key === "broken-tgs" ? new Uint8Array([1, 2, 3]) : new TextEncoder().encode(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360"><rect width="640" height="360" fill="#35606b"/><circle cx="480" cy="110" r="46" fill="#ffd27a"/><path d="M0 360L200 150 330 280 430 200 640 360z" fill="#17343c"/></svg>`),
    join_voice: ({ serverId, topicId, name }) => {
      setVoice({ status: "connecting", server_id: serverId, topic_id: topicId, room_id: -1001, channel_name: name });
      setVoice({
        status: "connected",
        participants: [person(me), person(people[1], { screen: { endpoint: "kostya-screen", paused: false } }), person(people[2], { camera: { endpoint: "lena-camera", paused: false } }), person(people[3], { muted: true })],
      });
      emit("speaking", [2]);
    },
    leave_voice: () => setVoice({ status: "idle", server_id: null, topic_id: null, channel_name: "", participants: [], direct: null, camera: false, screen: false }),
    start_call: ({ userId }) => talk(userId, "calling"),
    answer_call: () => {
      const { user } = state.ringing;
      ring(null);
      talk(user.id, "connected", { emojis: "🐢🎺🍋🚀" });
    },
    decline_call: () => ring(null),
    incoming_call: () => state.ringing ?? null,
    refresh_seen: ({ userId }) => (userId === 4 ? { k: "at", v: now - 300 } : { k: "online" }),
    rename_channel: ({ name, topicId }) => {
      state.renamed = { ...state.renamed, [topicId]: name };
      emit("channels_changed", { server_id: -1001 });
    },
    send_file: ({ headers }) => {
      const text = (key) => decodeURIComponent(headers[key]);
      return message(me, text("x-caption"), 0, { chat_id: Number(text("x-chat")), topic_id: headers["x-topic"] ? Number(text("x-topic")) : null, attachment: { kind: "photo", name: text("x-name"), mime: "image/svg+xml", size: 9000, width: 640, height: 360, key: "photo" } });
    },
    set_muted: ({ muted }) => setVoice({ muted }),
    set_deafened: ({ deafened }) => setVoice({ deafened, muted: deafened }),
    video_sources: () => ({ screens: [{ id: "s", name: "Экран 1 — 2560×1440" }, { id: "w", name: "Окно: Minecraft" }], cameras: [{ id: "c", name: "Веб-камера" }] }),
    video_frame: ({ key, after, maxWidth }) => frame(key, after, maxWidth),
    plugins: () => state.plugins,
    qr_login: () => '<svg xmlns="http://www.w3.org/2000/svg" width="220" height="220"><rect width="220" height="220" fill="#ccc"/></svg>',
    plugin_call: () => null,
    viewing: () => null,
    requested_chat: () => null,
    mute_chat: ({ chatId, topicId, seconds }) => {
      const scope = state.account.scopes.find((s) => s.scope === (chatId > 0 ? "people" : "groups"));
      scope.exceptions = [...scope.exceptions.filter((e) => e.chat_id !== chatId), { chat_id: chatId, name: people.find((p) => p.id === chatId)?.name ?? "Группа", muted: seconds !== 0 }];
      emit("mute_changed", { chat_id: chatId, topic_id: topicId, muted: seconds !== 0 });
    },
    profile: ({ userId }) => ({
      user: people.find((p) => p.id === userId) ?? people[1], about: "Играю по вечерам, пишу на Rust", phone: userId === 2 ? "+7 900 000-00-00" : null,
      seen: userId === 4 ? { k: "at", v: now - 90000 } : { k: "online" }, common_groups: 3, contact: userId === 2, blocked: false, muted: false,
    }),
    group: ({ id }) => ({
      id, title: "Вечерние катки", about: "Играем каждый вечер", username: "evening_games", avatar: null, members: 5, muted: false, forum: true, slow_mode: 0,
      permissions: { text: true, media: true, stickers: true, links: true, polls: true, invite: true, pin: false, info: false, topics: false },
      owner: true, can_edit: true, can_restrict: true, can_promote: true, can_invite: true, supergroup: true,
    }),
    group_members: () => people.map((user, i) => ({ user, role: ["owner", "admin", "member", "member", "member"][i], title: null })),
    own_profile: () => ({ first_name: "Аня", last_name: "Морозова", about: "", username: "anya", phone: "+7 900 111-22-33" }),
    account_devices: () => ({ ttl_days: 180, list: [
      { id: "1", app: "TgDisco 0.1.2", device: "Debian 13", place: "Германия", active: now, current: true },
      { id: "9007199254740993", app: "Telegram Desktop 6.3", device: "Windows 11", place: "Германия", active: now - 90000, current: false },
    ] }),
    privacy: () => [["phone", "nobody"], ["last_seen", "contacts"], ["direct_calls", "everyone"], ["find_by_phone", "contacts"]].map(([topic, audience]) => ({ topic, audience, exceptions: topic === "last_seen" ? 1 : 0 })),
    privacy_people: ({ topic }) => ({ allow: topic === "last_seen" ? [people[2]] : [], deny: [] }),
    set_privacy_people: () => null,
    security: () => ({
      password: true, hint: "кот", recovery: false, history_ttl: 0, account_ttl: 548, sensitive: false, sensitive_can_change: true, archive_strangers: false, keep_archived: true,
      sites: [{ id: "9007199254740995", domain: "example.org", browser: "Firefox, Linux", place: "Германия", active: now - 200000 }],
    }),
    account_notifications: () => state.account,
    set_notify_scope: ({ rules }) => void Object.assign(state.account.scopes.find((s) => s.scope === rules.scope), { ...rules, exceptions: state.account.scopes.find((s) => s.scope === rules.scope).exceptions }),
    forget_notify_exception: ({ chatId }) => state.account.scopes.forEach((s) => (s.exceptions = s.exceptions.filter((e) => e.chat_id !== chatId))),
    reset_notifications: () => state.account.scopes.forEach((s) => Object.assign(s, { enabled: true, preview: true, sound: true, exceptions: [] })),
    cache_usage: () => state.cache,
    clear_cache: () => void (state.cache = { media: 0, avatars: 0, stickers: 0 }),
    pick_downloads: () => "/media/диск/Видео",
    reset_settings: () => (state.settings = { ...state.settings, appearance: undefined, storage: undefined, system: undefined }),
    metered: () => params.has("metered"),
    blocked_people: () => [people[3]],
    background_allowed: () => true,
    sticker_sets: () => [{ id: "recent", title: "Недавние", count: 0 }, { id: "favorite", title: "Избранные", count: 0 }, { id: "77", title: "Коты", count: 24 }],
    // Второго эмодзи «больше нет»: на его месте остаётся обычный.
    custom_emoji: ({ ids }) => ids.filter((id) => id !== "9007199254740999").map((id) => ({ id, mime: "application/x-tgsticker", mono: false })),
    sticker_set: ({ id }) => (id === "77" ? Array.from({ length: 24 }, (_, i) => ({ id: `90071992547409${i + 10}`, emoji: "🐱", preview: `sticker:${i}:preview` })) : []),
    send_sticker: ({ chatId, topicId }) => message(me, "", 0, { chat_id: chatId, topic_id: topicId, attachment: { kind: "sticker", name: "🐱", mime: "application/x-tgsticker", size: 9000, width: 180, height: 180, key: "tgs" } }),
    start_voice_note: () => null,
    send_voice_note: ({ chatId, topicId }) => message(me, "", 0, { chat_id: chatId, topic_id: topicId, attachment: { kind: "voice", name: "voice.ogg", mime: "audio/wav", size: 9000, width: null, height: null, duration: 2, waveform: [3, 9, 27, 31, 12], unheard: true, key: "voice" } }),
  };
  window.__TAURI__ = {
    core: {
      convertFileSrc: () => "/plugin/",
      // Файлы идут телом запроса, а сведения о них — заголовками.
      invoke: async (name, data, options) => {
        const args = options?.headers ? { headers: options.headers, size: data.length } : data;
        calls.push([name, args]);
        return structuredClone((await commands[name]?.(args ?? {})) ?? null);
      },
    },
    event: { listen: async (_, handler) => handlers.push(handler) },
  };
  const label = params.get("window") ?? "main";
  window.__TAURI_INTERNALS__ = { metadata: { currentWindow: { label } } };
  window.mock = { ready: () => handlers.length > 0, calls, emit, state, people, setVoice, message, talk, ring, person };
})();
