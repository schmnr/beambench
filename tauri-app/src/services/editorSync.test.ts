import { expect, it, vi } from 'vitest';
import { startEditorSync } from './editorSync';
import { useUiStore } from '../stores/uiStore';
import { useCameraStore } from '../stores/cameraStore';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', async importOriginal => ({
  ...await importOriginal<typeof import('@tauri-apps/api/core')>(),
  isTauri: () => true,
  invoke,
}));

it('hands off only portable choices and acknowledges them after applying the stored values', async () => {
  localStorage.setItem('unrelated-secret', 'private');
  localStorage.setItem('beambench.favorite-fonts', JSON.stringify(['Old']));
  const tone = { exposure: 0.5, shadows: 0 };
  const text = { ...useUiStore.getState().textDefaults, bold: true };
  invoke.mockResolvedValueOnce({ favorite_fonts: ['New'], tone, text_defaults: text, review: null, discovery: 'report-123' })
    .mockResolvedValue({});
  await startEditorSync();
  expect(invoke).toHaveBeenCalledTimes(2);
  const [first, second] = invoke.mock.calls;
  expect(first[0]).toBe('sync_editor_choices');
  expect(first[1].choices.favorite_fonts).toEqual(['Old']);
  expect(JSON.stringify(first[1])).not.toContain('private');
  expect(second[1].choices).toMatchObject({ favorite_fonts: ['New'], tone, text_defaults: text, review: null, discovery: 'report-123' });
  expect(useUiStore.getState().textDefaults.bold).toBe(true);
  expect(useCameraStore.getState().overlayTone).toEqual(tone);
  localStorage.setItem('beambench.favorite-fonts', JSON.stringify(['Later']));
  window.dispatchEvent(new Event('beambench:library-preferences'));
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(3));
  expect(invoke.mock.calls[2][1].choices.favorite_fonts).toEqual(['Later']);
});
