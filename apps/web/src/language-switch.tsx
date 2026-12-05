import { useTranslation } from 'react-i18next';

import { changeLanguage } from './i18n';

/**
 * The fr/en buttons, on the home page and on public pages. Français and English are language
 * autonyms: invariant across locales by convention, not by omission.
 */
export default function LanguageSwitch() {
  const { i18n } = useTranslation();
  return (
    <>
      <button
        type="button"
        aria-pressed={i18n.language === 'fr'}
        onClick={() => void changeLanguage('fr')}
      >
        Français
      </button>
      <button
        type="button"
        aria-pressed={i18n.language === 'en'}
        onClick={() => void changeLanguage('en')}
      >
        English
      </button>
    </>
  );
}
