const MAX_DICE = 50;

/** Разбирает «3d6+2», «d20», «20» и пустую строку. */
export function parse(text) {
  const found = /^(?:(\d*)d)?(\d+)?\s*([+-]\s*\d+)?$/i.exec(text.trim());
  if (!found) return null;
  const count = Number(found[1] || 1);
  const sides = Number(found[2] ?? 6);
  const bonus = Number((found[3] ?? "0").replace(/\s/g, ""));
  if (count < 1 || count > MAX_DICE || sides < 2 || sides > 1000) return null;
  return { count, sides, bonus };
}

/** Честный бросок: остаток от деления чуть чаще давал бы маленькие числа. */
function roll(sides) {
  const limit = Math.floor(2 ** 32 / sides) * sides;
  const value = new Uint32Array(1);
  do crypto.getRandomValues(value);
  while (value[0] >= limit);
  return (value[0] % sides) + 1;
}

globalThis.tgdisco?.command("roll", "Бросить кубики: 3d6+2", (args) => {
  const dice = parse(args);
  if (!dice) throw new Error("Напишите, например, /roll 3d6+2: до 50 кубиков, до 1000 граней");
  const rolls = Array.from({ length: dice.count }, () => roll(dice.sides));
  const total = rolls.reduce((sum, value) => sum + value, dice.bonus);
  const sign = dice.bonus > 0 ? `+${dice.bonus}` : dice.bonus || "";
  const details = rolls.length > 1 || dice.bonus ? ` (${rolls.join(" + ")}${sign && ` ${sign}`})` : "";
  return `🎲 ${dice.count}d${dice.sides}${sign}: **${total}**${details}`;
});
