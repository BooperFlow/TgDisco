// Тонкая прослойка к тому, что из WASM делать неудобно или медленно: IPC Tauri, WebGL, фреймы.

const tauri = () => window.__TAURI__;

// ------------------------------------------------------------------ IPC

export async function invoke(command, args) {
  const answer = await tauri().core.invoke(command, JSON.parse(args));
  return JSON.stringify(answer ?? null);
}

export async function invokeBytes(command, bytes, headers) {
  const encoded = Object.fromEntries(
    Object.entries(JSON.parse(headers)).map(([name, value]) => [name, encodeURIComponent(value)]),
  );
  const answer = await tauri().core.invoke(command, bytes, { headers: encoded });
  return JSON.stringify(answer ?? null);
}

export function listen(name, handler) {
  return tauri().event.listen(name, (event) => handler(JSON.stringify(event.payload)));
}

/** Остальные окна — главное; на Android их имена меняются: main, main-1, … */
// Хранилище бывает запрещено или переполнено — недавние эмодзи того не стоят.
export function recall(key) {
  try { return localStorage.getItem(key) ?? undefined; } catch { return undefined; }
}

export function remember(key, value) {
  try { localStorage.setItem(key, value); } catch { /* останется без недавних */ }
}

export function inOverlay() {
  return window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label === "overlay";
}

export function openUrl(url) {
  if (/^(https?|tg):\/\//i.test(url)) {
    tauri().core.invoke("plugin:opener|open_url", { url }).catch(console.error);
  }
}

export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // В WebView без Clipboard API остаётся только старый способ.
    const area = document.createElement("textarea");
    area.value = text;
    document.body.append(area);
    area.select();
    document.execCommand("copy");
    area.remove();
  }
}

// ------------------------------------------------------------------ файлы и картинки

const MEDIA_LIMIT = 300;
const media = new Map();

export function mediaUrl(key, mime) {
  const known = media.get(key);
  if (known) {
    // Свежее использование — в конец очереди на вытеснение.
    media.delete(key);
    media.set(key, known);
    return known;
  }
  const url = tauri()
    .core.invoke("media", { key })
    .then((data) => URL.createObjectURL(new Blob([new Uint8Array(data)], { type: mime })));
  media.set(key, url);
  url.catch(() => media.delete(key));
  if (media.size > MEDIA_LIMIT) {
    const [oldest, promise] = media.entries().next().value;
    media.delete(oldest);
    promise.then(URL.revokeObjectURL, () => {});
  }
  return url;
}

const read = async (file) => ({
  name: file.name || "image.png",
  mime: file.type,
  data: new Uint8Array(await file.arrayBuffer()),
});

export const objectUrl = (data, type) => URL.createObjectURL(new Blob([data], { type }));
export const revokeUrl = (url) => URL.revokeObjectURL(url);

export function pickFile(accept) {
  return new Promise((resolve, reject) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = accept;
    input.onchange = () => (input.files[0] ? read(input.files[0]).then(resolve, reject) : resolve(null));
    input.oncancel = () => resolve(null);
    input.click();
  });
}

export async function transferredFile(transfer) {
  const file = transfer?.files?.[0];
  return file ? read(file) : null;
}

// ------------------------------------------------------------------ окно

export const narrow = () => matchMedia("(max-width: 720px)").matches;
export const focused = () => document.hasFocus();
/** Лента сдвигается вместе с полем ввода: иначе клавиатура закрывала бы последние сообщения. */
export function followResize(list) {
  let height = 0, top = 0, moved = 0;
  list.addEventListener("scroll", () => {
    top = list.scrollTop;
    moved = performance.now();
  }, { passive: true });
  new ResizeObserver(() => {
    const before = height;
    height = list.clientHeight;
    if (!before || !height) return;
    if (height < before) list.scrollTop += before - height;
    // Пока ленту листают, её место выбирает палец.
    else if (performance.now() - moved > 600) list.scrollTop = top + before - height;
  }).observe(list);
}
export function startsTyping(event) {
  const at = document.activeElement;
  if (at?.isContentEditable || at?.matches("input, textarea, select")) return false;
  if (event.ctrlKey || event.metaKey) return !event.altKey && event.code === "KeyV";
  // Пробел нажимает выбранную кнопку.
  if (event.key === " " && at?.matches("button, a, summary")) return false;
  return !event.altKey && (event.key.length === 1 || event.key === "Dead" || event.key === "Process");
}
export const onPlain = (event) => !event.target.closest("button, a, audio, video, input, .menu-anchor, .spoiler");
export const clearSelection = () => getSelection()?.removeAllRanges();

export function whenVisible(element, then) {
  const watcher = new IntersectionObserver(
    (entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        watcher.disconnect();
        then();
      }
    },
    { rootMargin: "200px" },
  );
  watcher.observe(element);
}

// ------------------------------------------------------------------ вид

const calm = () => "calm" in document.documentElement.dataset || matchMedia("(prefers-reduced-motion: reduce)").matches;
const lightSystem = matchMedia("(prefers-color-scheme: light)");

export const systemLight = () => lightSystem.matches;
export const onSystemLight = (then) => lightSystem.addEventListener("change", () => then());

/** `look` — JSON `{theme, colors, wallpaper, calm, system}`. */
export function applyLook(look) {
  const { theme, colors, wallpaper, calm, system } = JSON.parse(look);
  const { dataset } = document.documentElement;
  Object.assign(dataset, { theme, wallpaper });
  if (calm) dataset.calm = "";
  else delete dataset.calm;
  let style = document.getElementById("look");
  if (!style) {
    style = document.createElement("style");
    style.id = "look";
    // Темы из плагинов стоят позже и поэтому важнее.
    const themes = document.getElementById("themes");
    if (themes) themes.before(style);
    else document.head.append(style);
  }
  style.textContent = colors;
  followSystem = system;
  document.dispatchEvent(new Event("tgd-look"));
  tellSystem();
}

let followSystem = false;
let told = "";

/** Рамка окна и полосы телефона продолжают цвет страницы, какой бы темой он ни был задан. */
function tellSystem() {
  if (inOverlay()) return;
  const [red, green, blue] = getComputedStyle(document.body).backgroundColor.match(/[\d.]+/g).map(Number);
  const args = {
    system: followSystem,
    light: red * 0.3 + green * 0.59 + blue * 0.11 > 128,
    color: ((255 << 24) | (red << 16) | (green << 8) | blue) >>> 0,
  };
  const text = JSON.stringify(args);
  if (text === told) return;
  told = text;
  tauri().core.invoke("set_look", args).catch(console.warn);
}

// ------------------------------------------------------------------ стикеры

// Анимация приходит сжатой от незнакомых людей: распаковать гигабайт нулей нельзя.
const TGS_LIMIT = 8 * 1024 * 1024;
const animations = new Map();
let player = null;

async function unpack(data) {
  const stream = new Blob([data]).stream().pipeThrough(new DecompressionStream("gzip"));
  const reader = stream.getReader();
  const decoder = new TextDecoder();
  let text = "";
  for (let size = 0; ; ) {
    const { done, value } = await reader.read();
    if (done) return text + decoder.decode();
    size += value.length;
    if (size > TGS_LIMIT) {
      reader.cancel();
      throw new Error("анимация слишком большая");
    }
    text += decoder.decode(value, { stream: true });
  }
}

function animation(key) {
  let text = animations.get(key);
  if (!text) {
    text = tauri()
      .core.invoke("media", { key })
      .then((data) => unpack(new Uint8Array(data)));
    text.catch(() => animations.delete(key));
    animations.set(key, text);
    if (animations.size > 60) animations.delete(animations.keys().next().value);
  }
  return text;
}

async function lottieSticker(host, key) {
  player ??= import("/lottie.js").then((module) => module.default);
  const [lottie, text] = await Promise.all([player, animation(key)]);
  if (!host.isConnected) return null;
  const shown = lottie.loadAnimation({
    container: host,
    renderer: "canvas",
    loop: true,
    autoplay: false,
    // Проигрыватель правит данные под себя, поэтому каждому своя копия.
    animationData: JSON.parse(text),
    rendererSettings: { clearCanvas: true },
  });
  return { play: () => shown.play(), pause: () => shown.pause(), remove: () => shown.destroy() };
}

async function videoSticker(host, key, mime) {
  const video = document.createElement("video");
  Object.assign(video, { muted: true, loop: true, playsInline: true, src: await mediaUrl(key, mime) });
  await new Promise((resolve, reject) => {
    video.onloadeddata = resolve;
    video.onerror = () => reject(new Error("видео не воспроизводится"));
  });
  host.append(video);
  return { play: () => video.play().catch(() => {}), pause: () => video.pause(), remove: () => video.remove() };
}

async function stillSticker(host, key, mime) {
  const image = new Image();
  image.src = await mediaUrl(key, mime);
  await image.decode();
  host.append(image);
  return { play() {}, pause() {}, remove: () => image.remove() };
}

/** Показывает стикер в `host`; двигается он, только пока виден. */
export function showSticker(host, key, mime, onFail) {
  let shown = null;
  let visible = false;
  let gone = false;
  const update = () => (visible && !calm() && !document.hidden ? shown?.play() : shown?.pause());
  const watcher = new IntersectionObserver((entries) => {
    visible = entries.at(-1).isIntersecting;
    update();
  });
  const show = mime === "application/x-tgsticker" ? lottieSticker : mime.startsWith("video/") ? videoSticker : stillSticker;
  show(host, key, mime).then(
    (ready) => {
      if (gone) return ready?.remove();
      shown = ready;
      watcher.observe(host);
    },
    (error) => {
      console.warn("стикер", error);
      if (!gone) onFail();
    },
  );
  document.addEventListener("visibilitychange", update);
  document.addEventListener("tgd-look", update);
  return () => {
    gone = true;
    watcher.disconnect();
    document.removeEventListener("tgd-look", update);
    document.removeEventListener("visibilitychange", update);
    shown?.remove();
  };
}

// ------------------------------------------------------------------ видео

const VERTEX = `
attribute vec2 corner; varying vec2 at; uniform float turn;
void main() {
  gl_Position = vec4(corner, 0.0, 1.0);
  vec2 p = corner * 0.5; float c = cos(turn), s = sin(turn);
  at = vec2(c * p.x - s * p.y, -(s * p.x + c * p.y)) + 0.5;
}`;
const FRAGMENT = `
precision mediump float; varying vec2 at; uniform sampler2D y, u, v;
void main() {
  float l = 1.1643 * (texture2D(y, at).r - 0.0625);
  float b = texture2D(u, at).r - 0.5, r = texture2D(v, at).r - 0.5;
  gl_FragColor = vec4(l + 1.5958 * r, l - 0.39173 * b - 0.8129 * r, l + 2.017 * b, 1.0);
}`;

function webglPainter(canvas) {
  const gl = canvas.getContext("webgl", { alpha: false, antialias: false });
  if (!gl) return null;
  const program = gl.createProgram();
  for (const [type, source] of [
    [gl.VERTEX_SHADER, VERTEX],
    [gl.FRAGMENT_SHADER, FRAGMENT],
  ]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  const corner = gl.getAttribLocation(program, "corner");
  gl.enableVertexAttribArray(corner);
  gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  ["y", "u", "v"].forEach((name, unit) => {
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    for (const [option, value] of [
      [gl.TEXTURE_MIN_FILTER, gl.LINEAR],
      [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
      [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE],
      [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE],
    ]) {
      gl.texParameteri(gl.TEXTURE_2D, option, value);
    }
    gl.uniform1i(gl.getUniformLocation(program, name), unit);
  });
  const turn = gl.getUniformLocation(program, "turn");
  return ({ width, height, rotation, planes }) => {
    const sideways = rotation % 180 !== 0;
    canvas.width = sideways ? height : width;
    canvas.height = sideways ? width : height;
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform1f(turn, (rotation * Math.PI) / 180);
    planes.forEach(([data, w, h], unit) => {
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.LUMINANCE, w, h, 0, gl.LUMINANCE, gl.UNSIGNED_BYTE, data);
    });
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  };
}

// Запасной путь для WebView без WebGL: медленнее, но картинка есть.
function plainPainter(canvas) {
  const context = canvas.getContext("2d");
  return ({ width, height, planes }) => {
    canvas.width = width;
    canvas.height = height;
    const image = context.createImageData(width, height);
    const [[y], [u, chroma], [v]] = planes;
    for (let row = 0, out = 0; row < height; row++) {
      for (let column = 0; column < width; column++, out += 4) {
        const c = (row >> 1) * chroma + (column >> 1);
        const l = 1.1643 * (y[row * width + column] - 16);
        const b = u[c] - 128;
        const r = v[c] - 128;
        image.data[out] = l + 1.5958 * r;
        image.data[out + 1] = l - 0.39173 * b - 0.8129 * r;
        image.data[out + 2] = l + 2.017 * b;
        image.data[out + 3] = 255;
      }
    }
    context.putImageData(image, 0, 0);
  };
}

export function parseFrame(buffer) {
  const [number, width, height, rotation] = new Uint32Array(buffer.slice(0, 16));
  const [cw, ch] = [(width + 1) >> 1, (height + 1) >> 1];
  const luma = width * height;
  const plane = (from, w, h) => [new Uint8Array(buffer, 16 + from, w * h), w, h];
  const planes = [plane(0, width, height), plane(luma, cw, ch), plane(luma + cw * ch, cw, ch)];
  return { number, width, height, rotation, planes };
}

/** Рисует поток `key` на холсте, пока не позовут возвращённую функцию. */
export function playVideo(canvas, key) {
  let alive = true;
  let after = 0;
  let paint = null;
  (async () => {
    while (alive) {
      const shown = canvas.clientWidth * (window.devicePixelRatio || 1);
      try {
        if (shown > 0 && !document.hidden) {
          const args = { key, after, maxWidth: Math.ceil(shown) };
          const answer = await tauri().core.invoke("video_frame", args);
          const buffer = answer instanceof ArrayBuffer ? answer : new Uint8Array(answer).buffer;
          if (buffer.byteLength > 16 && alive) {
            const frame = parseFrame(buffer);
            after = frame.number;
            paint ??= webglPainter(canvas) ?? plainPainter(canvas);
            paint(frame);
            canvas.classList.add("live");
          }
        }
      } catch (error) {
        console.error(error);
        await new Promise((resume) => setTimeout(resume, 500));
      }
      await new Promise((resume) => setTimeout(resume, document.hidden ? 300 : 12));
    }
  })();
  return () => {
    alive = false;
  };
}

// ------------------------------------------------------------------ плагины

const plugins = new Map();
const running = new Map();
let commandId = 0;
let dock = null;

/** Запускает включённые плагины и убирает выключенные. `list` — JSON `[{id, version}]`. */
export function syncPlugins(list, onCommand) {
  if (!dock) {
    dock = document.createElement("div");
    dock.id = "plugin-dock";
    document.body.append(dock);
    window.addEventListener("message", (event) => pluginMessage(event));
  }
  const wanted = new Map(JSON.parse(list).map((plugin) => [plugin.id, plugin.version]));
  for (const [id, plugin] of plugins) {
    if (wanted.get(id) !== plugin.version) {
      plugin.frame.remove();
      plugins.delete(id);
    }
  }
  for (const [id, version] of wanted) {
    if (plugins.has(id)) continue;
    const frame = document.createElement("iframe");
    // Без allow-same-origin у фрейма нет доступа ни к окну приложения, ни к IPC.
    frame.setAttribute("sandbox", "allow-scripts");
    frame.setAttribute("referrerpolicy", "no-referrer");
    frame.src = `${tauri().core.convertFileSrc("", "plugin")}${id}/`;
    plugins.set(id, { frame, version, onCommand });
    dock.append(frame);
  }
}

function pluginMessage({ source, data }) {
  if (!data || data.tgdisco !== 1) return;
  const found = [...plugins].find(([, plugin]) => plugin.frame.contentWindow === source);
  if (!found) return;
  const [id, plugin] = found;
  if (data.kind === "register") {
    if (/^[a-z0-9_]{1,32}$/.test(data.name)) {
      plugin.onCommand(id, data.name, String(data.description ?? "").slice(0, 100));
    }
  } else if (data.kind === "call") {
    const reply = (answer) => source.postMessage({ tgdisco: 1, kind: "answer", id: data.id, ...answer }, "*");
    tauri()
      .core.invoke("plugin_call", { id, method: String(data.method), args: data.args ?? {} })
      .then((value) => reply({ value }), (error) => reply({ error: String(error) }));
  } else if (data.kind === "command_result") {
    const waiting = running.get(data.id);
    if (waiting?.plugin !== id) return;
    running.delete(data.id);
    if (data.error != null) waiting.reject(String(data.error));
    else waiting.resolve(data.text == null ? null : String(data.text));
  }
}

export function pluginEvent(id, event) {
  const message = { tgdisco: 1, kind: "event", ...JSON.parse(event) };
  plugins.get(id)?.frame.contentWindow?.postMessage(message, "*");
}

export function runCommand(plugin, name, args, chat) {
  return new Promise((resolve, reject) => {
    const target = plugins.get(plugin)?.frame.contentWindow;
    if (!target) return reject("Плагин не запущен");
    const id = ++commandId;
    running.set(id, { plugin, resolve, reject });
    setTimeout(() => {
      if (running.delete(id)) reject("Плагин не ответил за 15 секунд");
    }, 15000);
    target.postMessage({ tgdisco: 1, kind: "command", id, name, args, chat: JSON.parse(chat) }, "*");
  });
}

export function showPlugin(shown) {
  for (const [id, plugin] of plugins) plugin.frame.classList.toggle("shown", id === shown);
  dock?.classList.toggle("open", plugins.has(shown));
}

/** Стили включённых тем; внешние ресурсы им запрещает CSP приложения. */
export function applyThemes(css) {
  let element = document.getElementById("themes");
  if (!element) {
    element = document.createElement("style");
    element.id = "themes";
    document.head.append(element);
  }
  element.textContent = css;
  tellSystem();
}
