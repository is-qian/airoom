import { enLocale } from './en';
import { zhCnLocale } from './zh-CN';
import type { LocaleDefinition, TranslationMessages } from './types';

export type { LocaleDefinition, TranslationMessages } from './types';
export type Lang = string;

/**
 * Registry of all UI language packs.
 * To add a new language:
 * 1. Create `src/locales/<lang>.ts` implementing `LocaleDefinition`.
 * 2. Import and append it to `SUPPORTED_LOCALES` below.
 */
export const SUPPORTED_LOCALES: LocaleDefinition[] = [enLocale, zhCnLocale];

export const DEFAULT_LOCALE: LocaleDefinition = enLocale;
export const DEFAULT_LANG: Lang = DEFAULT_LOCALE.code;

const LOCALE_BY_CODE: Record<string, LocaleDefinition> = Object.fromEntries(
  SUPPORTED_LOCALES.map((loc) => [loc.code.toLowerCase(), loc]),
);

export function normalizeLang(value?: string | null): Lang {
  if (!value) return DEFAULT_LOCALE.code;
  const lower = value.trim().toLowerCase();
  const exact = LOCALE_BY_CODE[lower];
  if (exact) return exact.code;
  const byPrefix = SUPPORTED_LOCALES.find((loc) =>
    loc.prefixes.some((prefix) => lower.startsWith(prefix.toLowerCase())),
  );
  return byPrefix ? byPrefix.code : DEFAULT_LOCALE.code;
}

export function getLocale(lang?: string | null): LocaleDefinition {
  const code = normalizeLang(lang);
  return LOCALE_BY_CODE[code.toLowerCase()] ?? DEFAULT_LOCALE;
}

export function getNextLang(current?: string | null): Lang {
  const code = normalizeLang(current);
  const idx = SUPPORTED_LOCALES.findIndex((loc) => loc.code === code);
  const next = SUPPORTED_LOCALES[(idx + 1) % SUPPORTED_LOCALES.length];
  return next ? next.code : DEFAULT_LOCALE.code;
}

export function getT(lang?: string | null): TranslationMessages {
  return getLocale(lang).messages;
}
