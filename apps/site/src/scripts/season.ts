export function winterAt(date: Date) {
  const day = date.getDate();
  if (date.getFullYear() !== 2026 || date.getMonth() !== 11 || day < 19) {
    return { snow: 0, christmas: false };
  }
  const snow = day <= 25 ? 4 + (day - 19) : 10 * (1 - (day - 25) / 7);
  return { snow, christmas: day === 25 };
}

export function untilTomorrow(now: Date) {
  const next = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
  return next.getTime() - now.getTime();
}
