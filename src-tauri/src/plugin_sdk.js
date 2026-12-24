// Мост между плагином и TgDisco. Плагин живёт в изолированном фрейме: сюда приходят только
// события, на которые пользователь дал право, а каждый вызов ещё раз проверяет приложение.
(() => {
  const listeners = new Map();
  const commands = new Map();
  const pending = new Map();
  let lastId = 0;

  const post = (message) => parent.postMessage({ tgdisco: 1, ...message }, "*");
  const call = (method, args = {}) =>
    new Promise((resolve, reject) => {
      const id = ++lastId;
      pending.set(id, { resolve, reject });
      post({ kind: "call", id, method, args });
    });

  addEventListener("message", async ({ source, data }) => {
    if (source !== parent || !data || data.tgdisco !== 1) return;
    if (data.kind === "event") {
      for (const handler of listeners.get(data.event) ?? []) {
        try {
          await handler(data.data);
        } catch (error) {
          console.error(error);
        }
      }
    } else if (data.kind === "answer") {
      const waiting = pending.get(data.id);
      pending.delete(data.id);
      if (data.error != null) waiting?.reject(new Error(data.error));
      else waiting?.resolve(data.value);
    } else if (data.kind === "command") {
      let text = null;
      let error = null;
      try {
        text = (await commands.get(data.name)?.(data.args, data.chat)) ?? null;
      } catch (e) {
        error = String(e?.message ?? e);
      }
      post({ kind: "command_result", id: data.id, text: text && String(text), error });
    }
  });

  window.tgdisco = Object.freeze({
    /** Подписка: "message", "edited", "voice", "speaking". */
    on(event, handler) {
      if (!listeners.has(event)) listeners.set(event, new Set());
      listeners.get(event).add(handler);
      return () => listeners.get(event).delete(handler);
    },
    /** Команда чата `/name`. Возвращённый текст отправится от имени пользователя. */
    command(name, description, handler) {
      if (!/^[a-z0-9_]{1,32}$/.test(name)) throw new Error("Плохое имя команды: " + name);
      commands.set(name, handler);
      post({ kind: "register", name, description: String(description ?? "") });
    },
    sendMessage: (chat, text, topic = null) => call("messages.send", { chat, topic, text }),
    notice: (text) => call("notice", { text: String(text) }),
    voice: Object.freeze({
      setMuted: (value) => call("voice.set_muted", { value }),
      setDeafened: (value) => call("voice.set_deafened", { value }),
      setPreset: (preset) => call("voice.set_preset", { preset }),
    }),
    storage: Object.freeze({
      get: (key) => call("storage.get", { key }),
      set: (key, value) => call("storage.set", { key, value }),
    }),
  });
})();
