const spoken = new Map(); // id → миллисекунды
const names = new Map();
let speaking = new Set();
let checked = Date.now();
let channel = null;

document.head.insertAdjacentHTML(
  "beforeend",
  `<style>
    body { margin: 0; padding: 16px; font: 15px system-ui, sans-serif; color: #e6eeec; background: #141c1f; }
    h1 { font-size: 1.1rem; margin: 0 0 12px; }
    p { color: #9ab0b0; }
    li { display: grid; grid-template-columns: 1fr auto; gap: 4px 8px; margin-bottom: 10px; }
    ul { list-style: none; padding: 0; }
    i { grid-column: 1 / -1; height: 6px; border-radius: 3px; background: #23c4a9; }
  </style>`,
);
document.body.innerHTML = "<h1>Эфирное время</h1><ul></ul><p></p>";
const list = document.querySelector("ul");
const note = document.querySelector("p");

function count() {
  const now = Date.now();
  for (const id of speaking) spoken.set(id, (spoken.get(id) ?? 0) + now - checked);
  checked = now;
}

function draw() {
  count();
  const rows = [...spoken].sort((a, b) => b[1] - a[1]);
  const longest = rows[0]?.[1] ?? 1;
  list.replaceChildren(
    ...rows.map(([id, time]) => {
      const row = document.createElement("li");
      const name = document.createElement("span");
      const clock = document.createElement("span");
      const bar = document.createElement("i");
      // Имя выбирает другой человек, поэтому только textContent.
      name.textContent = names.get(id) ?? "Кто-то";
      const seconds = Math.round(time / 1000);
      clock.textContent = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
      bar.style.width = `${(time / longest) * 100}%`;
      row.append(name, clock, bar);
      return row;
    }),
  );
  note.textContent = rows.length ? "" : "Войдите в голосовой канал и поговорите.";
}

tgdisco.on("voice", (voice) => {
  // В новом канале считаем заново.
  if (voice.room_id && voice.room_id !== channel) {
    channel = voice.room_id;
    spoken.clear();
  }
  for (const { user } of voice.participants) names.set(user.id, user.name);
  if (voice.status === "idle") speaking = new Set();
});
tgdisco.on("speaking", (ids) => {
  count();
  speaking = new Set(ids);
});
setInterval(draw, 500);
draw();
