const HOUR = 3600;
const DAY = 24 * HOUR;

/** A duration in seconds, read by a person: minutes under an hour, hours under two days. */
export function formatDuration(seconds: number, language: string): string {
  const [amount, unit] =
    seconds < HOUR
      ? [seconds / 60, 'minute']
      : seconds < 2 * DAY
        ? [seconds / HOUR, 'hour']
        : [seconds / DAY, 'day'];
  return new Intl.NumberFormat(language, {
    style: 'unit',
    unit,
    unitDisplay: 'long',
    maximumFractionDigits: 1,
  }).format(amount);
}

/** A share from 0 to 1, as a whole percentage. */
export function formatRate(share: number, language: string): string {
  return new Intl.NumberFormat(language, { style: 'percent' }).format(share);
}

/** A day and time, in the reader's locale. */
export function formatMoment(iso: string, language: string): string {
  return new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeStyle: 'short' }).format(
    new Date(iso),
  );
}

/** The day `days` before `date`, as YYYY-MM-DD in UTC, the API's calendar. */
export function utcDay(date: Date, days = 0): string {
  return new Date(date.getTime() - days * DAY * 1000).toISOString().slice(0, 10);
}

/** Only an https url becomes a link: anything else (javascript:, data:) stays text. */
export function safeUrl(url: string | null | undefined): string | null {
  return url?.startsWith('https://') ? url : null;
}
