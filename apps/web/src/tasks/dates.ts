// Calendar days as the API stores them (`YYYY-MM-DD`, no time zone): the arithmetic runs in UTC
// so a day never shifts with the browser's offset or a daylight saving change.

/** Today in the browser's calendar, as the manager sees it. */
export function localDay(now: Date): string {
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

export function addDays(day: string, days: number): string {
  const date = new Date(`${day}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() + days);
  return date.toISOString().slice(0, 10);
}

/** The Monday that starts the week holding `day`. */
export function weekStart(day: string): string {
  const offset = (new Date(`${day}T00:00:00Z`).getUTCDay() + 6) % 7;
  return addDays(day, -offset);
}

export function weekDays(monday: string): string[] {
  return Array.from({ length: 7 }, (_, index) => addDays(monday, index));
}

/** The hour of an `HH:MM` time. */
export function hourOf(time: string): number {
  return Number(time.slice(0, 2));
}

/** Every start time the API accepts: 00:00 to 23:45, on 15-minute steps. */
export const START_TIMES: readonly string[] = Array.from({ length: 96 }, (_, index) => {
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${pad(Math.floor(index / 4))}:${pad((index % 4) * 15)}`;
});
