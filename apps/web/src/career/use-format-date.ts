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
