import { isNotEmpty, matches, maxLength } from 'class-validator';

export const DISPLAY_NAME_MAX_LENGTH = 200;

// Control and format characters (bidi marks and overrides, zero-width and tag characters) and
// line separators would make a name display misleadingly. ZWJ and ZWNJ stay allowed: some
// scripts need them in names.
export const NO_CONTROL_CHARACTER = /^(?:[^\p{Cc}\p{Cf}\p{Zl}\p{Zp}]|[\u200c\u200d])*$/u;

// A name of only joiners, blank symbols or marks would display as empty.
export const HAS_LETTER_OR_NUMBER = /[\p{L}\p{N}]/u;

/**
 * The person-name rule of the people DTOs, for a name that does not come through one (the OIDC
 * name claim): the trimmed name, or null when it breaks the rule.
 */
export function toDisplayName(value: unknown): string | null {
  if (typeof value !== 'string') return null;
  const name = value.trim();
  const valid =
    isNotEmpty(name) &&
    maxLength(name, DISPLAY_NAME_MAX_LENGTH) &&
    matches(name, NO_CONTROL_CHARACTER) &&
    matches(name, HAS_LETTER_OR_NUMBER);
  return valid ? name : null;
}
