import { act, cleanup, render, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { NativeMenuBridge } from '../../App';
import i18n from '../index';
import { useAppStore } from '../../stores/appStore';
import { makeAppSettings } from '../../test-utils/projectFixtures';
import { invoke } from '@tauri-apps/api/core';
import type { AppCommandDialogActions } from '../../commands/appCommands';

vi.mock('@tauri-apps/api/core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@tauri-apps/api/core')>()),
  invoke: vi.fn().mockResolvedValue(null),
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));
vi.mock('../../utils/platform', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../../utils/platform')>()),
  isNativeMenuActive: () => true,
}));

const deGate = vi.hoisted(() => {
  let markStarted!: () => void;
  let release!: () => void;
  const started = new Promise<void>((resolve) => {
    markStarted = resolve;
  });
  const blocked = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { markStarted, started, release, blocked };
});

const frGate = vi.hoisted(() => {
  let markStarted!: () => void;
  let release!: () => void;
  const started = new Promise<void>((resolve) => {
    markStarted = resolve;
  });
  const blocked = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { markStarted, started, release, blocked };
});

vi.mock('../../locales/de.json', async (importOriginal) => {
  deGate.markStarted();
  await deGate.blocked;
  return importOriginal();
});

vi.mock('../../locales/fr.json', async (importOriginal) => {
  frGate.markStarted();
  await frGate.blocked;
  return importOriginal();
});

const setLang = (lang: string) =>
  act(() => {
    useAppStore.setState({ settings: makeAppSettings({ display_language: lang }) });
  });

const menuFileLabels = () =>
  vi
    .mocked(invoke)
    .mock.calls.filter((call) => call[0] === 'rebuild_native_menu')
    .map((call) => (call[1] as { labels: { by_title: { File: string } } }).labels.by_title.File);

beforeEach(() => {
  vi.mocked(invoke).mockClear();
});

afterEach(async () => {
  cleanup();
  deGate.release();
  frGate.release();
  await i18n.changeLanguage('en');
});

it('keeps the latest language and native menu labels when switching back before a slow locale finishes loading', async () => {
  setLang('en');
  render(<NativeMenuBridge dialogActions={{} as AppCommandDialogActions} />);
  await waitFor(() => expect(menuFileLabels()).toEqual(['File']));

  setLang('de');
  await deGate.started;
  setLang('en');
  await waitFor(() => expect(menuFileLabels()).toEqual(['File', 'File']));

  deGate.release();
  await waitFor(() => expect(i18n.hasResourceBundle('de', 'translation')).toBe(true));
  // Wait a microtask turn so any stale async continuation would have executed.
  await act(async () => {
    await Promise.resolve();
  });

  expect(i18n.language).toBe('en');
  expect(menuFileLabels()).toEqual(['File', 'File']);
});

it('waits for an in-flight lazy locale load before rebuilding the native menu', async () => {
  setLang('en');
  render(<NativeMenuBridge dialogActions={{} as AppCommandDialogActions} />);
  await waitFor(() => expect(menuFileLabels()).toEqual(['File']));

  setLang('fr');
  await frGate.started;
  // While fr.json is still loading, the native menu must not prematurely rebuild
  // with fallback English labels.
  await act(async () => {
    await Promise.resolve();
  });
  expect(menuFileLabels()).toEqual(['File']);

  frGate.release();
  await waitFor(() => expect(i18n.language).toBe('fr'));
  await waitFor(() => expect(menuFileLabels()).toEqual(['File', 'Fichier']));
});
