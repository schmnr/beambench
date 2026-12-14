import type { ReactElement } from 'react';
import { afterEach } from 'vitest';
import { act, render, screen, type RenderResult } from '@testing-library/react';
import i18n, { DEFAULT_LOCALE } from '../i18n';

export interface RenderDialogOptions {
  /** Document theme, set the way the app does it (`data-theme` on the root). Default dark. */
  theme?: 'dark' | 'light';
  /** UI language. Default English. */
  locale?: string;
}

export type RenderDialogResult = RenderResult & {
  /** The element with role `dialog`. Throws if there is none or more than one. */
  dialog: () => HTMLElement;
};

const originalTheme = document.documentElement.dataset.theme;
let touched = false;

/** Put the theme and language back after every test that used `renderDialog`. */
afterEach(async () => {
  if (!touched) return;
  touched = false;
  if (originalTheme === undefined) delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = originalTheme;
  await act(async () => {
    await i18n.changeLanguage(DEFAULT_LOCALE);
  });
});

/**
 * Mount a dialog (i18n is ready from the test setup) with the requested theme and language. The
 * theme and language are restored automatically after each test (this module
 * registers its own `afterEach`), so a test that switches them cannot leak.
 * Testing Library's own cleanup unmounts the tree.
 */
export function renderDialog(ui: ReactElement, opts: RenderDialogOptions = {}): RenderDialogResult {
  touched = true;
  document.documentElement.dataset.theme = opts.theme ?? 'dark';
  // i18n is initialised by vitest.setup.ts and the bundles are inline, so this
  // switches synchronously, before anything is mounted to re-render.
  void i18n.changeLanguage(opts.locale ?? DEFAULT_LOCALE);
  const result = render(ui);
  return { ...result, dialog: () => screen.getByRole('dialog') };
}
