import i18next from 'i18next';
import { initReactI18next } from 'react-i18next';
import ICUImport from 'i18next-icu/cjs';
import { buildPseudoBundle } from './pseudo';
import {
  LOCALE_DEFINITIONS,
  LOCALE_MANIFEST,
  findLocaleDefinition,
  formatLocaleDisplayName,
} from './localeManifest';

import en from '../locales/en.json';

const ICU = (
  (ICUImport as unknown as { default?: typeof ICUImport }).default ?? ICUImport
);

type LocaleModule = { default: Record<string, unknown> };

const localeLoaders = {
  en: async (): Promise<LocaleModule> => ({ default: en }),
  de: () => import('../locales/de.json'),
  'es-ES': () => import('../locales/es-ES.json'),
  'es-419': () => import('../locales/es-419.json'),
  fr: () => import('../locales/fr.json'),
  it: () => import('../locales/it.json'),
  'pt-BR': () => import('../locales/pt-BR.json'),
  nl: () => import('../locales/nl.json'),
  pl: () => import('../locales/pl.json'),
  cs: () => import('../locales/cs.json'),
  sv: () => import('../locales/sv.json'),
  nb: () => import('../locales/nb.json'),
  da: () => import('../locales/da.json'),
  fi: () => import('../locales/fi.json'),
  hu: () => import('../locales/hu.json'),
  tr: () => import('../locales/tr.json'),
  el: () => import('../locales/el.json'),
  ru: () => import('../locales/ru.json'),
  sl: () => import('../locales/sl.json'),
  ja: () => import('../locales/ja.json'),
  ko: () => import('../locales/ko.json'),
  'zh-CN': () => import('../locales/zh-CN.json'),
  'zh-TW': () => import('../locales/zh-TW.json'),
} satisfies Record<string, () => Promise<LocaleModule>>;

export type SupportedLocale = keyof typeof localeLoaders;

const manifestLocaleCodes = LOCALE_DEFINITIONS.map((locale) => locale.code);
const resourceLocaleCodes = Object.keys(localeLoaders) as SupportedLocale[];
const manifestMatchesResources =
  manifestLocaleCodes.length === resourceLocaleCodes.length
  && new Set(manifestLocaleCodes).size === resourceLocaleCodes.length
  && manifestLocaleCodes.every((code) => code in localeLoaders)
  && resourceLocaleCodes.every((code) => manifestLocaleCodes.includes(code))
  && LOCALE_MANIFEST.defaultLocale in localeLoaders;

if (!manifestMatchesResources) {
  throw new Error('Locale manifest codes do not match the bundled translation resources');
}

export const SUPPORTED_LOCALES = Object.freeze(
  [...manifestLocaleCodes] as SupportedLocale[],
) as readonly SupportedLocale[];
export const DEFAULT_LOCALE = LOCALE_MANIFEST.defaultLocale as SupportedLocale;

export function getLocaleDisplayName(code: SupportedLocale): string {
  const locale = findLocaleDefinition(code);
  if (!locale) throw new Error(`Missing locale manifest entry for ${code}`);
  return formatLocaleDisplayName(locale);
}

// Keep English inline for synchronous first paint; load other locales on demand
// so the main bundle does not parse and retain 22 unused translation trees.
const resources: Record<string, { translation: Record<string, unknown> }> = {
  en: { translation: en },
};

const lazyLocaleBackend = {
  type: 'backend' as const,
  init() {},
  read(
    language: string,
    _namespace: string,
    callback: (error: unknown, data?: Record<string, unknown>) => void,
  ) {
    const loader = localeLoaders[language as SupportedLocale];
    if (!loader) {
      callback(null, {});
      return;
    }
    loader()
      .then((mod) => callback(null, mod.default))
      .catch((error: unknown) => callback(error));
  },
};

const inFlightLocaleLoads = new Map<string, Promise<void>>();

export async function ensureLocaleLoaded(code: string): Promise<void> {
  if (!code) return;
  await i18nReady;
  if (i18next.hasResourceBundle(code, 'translation')) return;

  const existing = inFlightLocaleLoads.get(code);
  if (existing) {
    await existing;
    return;
  }

  const loader = localeLoaders[code as SupportedLocale];
  if (!loader) return;

  const pending = loader()
    .then((mod) => {
      if (!i18next.hasResourceBundle(code, 'translation')) {
        i18next.addResourceBundle(code, 'translation', mod.default, true, true);
      }
    })
    .finally(() => {
      inFlightLocaleLoads.delete(code);
    });

  inFlightLocaleLoads.set(code, pending);
  await pending;
}

// Pseudo-locale: registered only in dev builds, never persisted.
// Switching to 'en-XA' must go through i18n.changeLanguage() directly,
// never through updateSettings({ display_language: 'en-XA' }) — the Rust
// validator (validate_locale_code) will reject it because it is absent
// from SUPPORTED_LOCALES. This intentional split keeps the persisted
// locale shape clean while still giving us a dev-time layout-stress tool.
if ((import.meta as ImportMeta & { env?: { DEV?: boolean } }).env?.DEV) {
  resources['en-XA'] = { translation: buildPseudoBundle(en) };
}

// Dev/test override: `?lang=<code>` in the URL sets the initial locale.
// Useful for manual browser-tab debugging during `npm run dev` and for
// any agent (Computer Use) doing visual checks against a specific locale
// without going through settings persistence. Production builds ignore
// this — they always boot in 'en' and switch when settings hydrate.
const dev = (import.meta as ImportMeta & { env?: { DEV?: boolean } }).env?.DEV;
let initialLanguage: string = DEFAULT_LOCALE;
if (dev && typeof window !== 'undefined') {
  const param = new URLSearchParams(window.location.search).get('lang');
  if (param && (SUPPORTED_LOCALES as readonly string[]).concat(['en-XA']).includes(param)) {
    initialLanguage = param;
  }
}

export const i18nReady = i18next
  .use(lazyLocaleBackend)
  .use(ICU)
  .use(initReactI18next)
  .init({
    resources,
    partialBundledLanguages: true,
    lng: initialLanguage,
    fallbackLng: DEFAULT_LOCALE,
    supportedLngs: dev ? [...SUPPORTED_LOCALES, 'en-XA'] : SUPPORTED_LOCALES,
    interpolation: { escapeValue: false },
    returnNull: false,
  });

export default i18next;
