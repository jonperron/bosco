import { useTranslation } from 'react-i18next';

/** Formats cents in the install's currency; without one known yet, as a plain amount. */
export function useFormatMoney(): (cents: number, currency: string | null) => string {
  const { i18n } = useTranslation();
  return (cents, currency) =>
    new Intl.NumberFormat(
      i18n.language,
      currency === null
        ? { minimumFractionDigits: 2, maximumFractionDigits: 2 }
        : { style: 'currency', currency },
    ).format(cents / 100);
}

const AMOUNT = /^(\d{1,10})(?:[.,](\d{1,2}))?$/;
/** The API's AMOUNT_MAX_CENTS: 10 million in the install's currency. */
const AMOUNT_MAX_CENTS = 1_000_000_000;

/**
 * An amount typed by hand ("1200", "1 200,50") in cents, up to `maxCents`; null when empty, NaN
 * when invalid.
 */
export function parseCents(text: string, maxCents = AMOUNT_MAX_CENTS): number | null {
  const compact = text.replace(/\s/g, ''); // \s covers the narrow spaces Intl puts in amounts
  if (compact === '') return null;
  const match = AMOUNT.exec(compact);
  if (match === null) return Number.NaN;
  const [, units = '0', fraction = ''] = match;
  const cents = Number(units) * 100 + Number(fraction.padEnd(2, '0'));
  return cents > maxCents ? Number.NaN : cents;
}

/** Cents as the text of an amount field: "1200.5" is shown "1200.50". */
export function centsToInput(cents: number | null): string {
  return cents === null ? '' : (cents / 100).toFixed(2);
}
