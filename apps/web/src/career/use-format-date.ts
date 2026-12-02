import { useTranslation } from 'react-i18next';

/** Formats an API date-time in the current language, in the browser's time zone. */
export function useFormatDate(): (isoDateTime: string) => string {
  const { i18n } = useTranslation();
  const format = new Intl.DateTimeFormat(i18n.language, {
    dateStyle: 'medium',
    timeStyle: 'short',
  });
  return (isoDateTime) => format.format(new Date(isoDateTime));
}

/** Formats an API calendar day ("2027-06-30") in the current language, with no time zone shift. */
export function useFormatDay(): (isoDate: string) => string {
  const { i18n } = useTranslation();
  const format = new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium', timeZone: 'UTC' });
  return (isoDate) => format.format(new Date(`${isoDate}T00:00:00Z`));
}
