import '@testing-library/jest-dom/vitest';
import { describe, expect, it, vi } from 'vitest';
import i18n, { ensureLocaleLoaded } from '../../i18n';
import { CutSettingsEditor } from '../../components/layers/CutSettingsEditor';
import { useProjectStore } from '../../stores/projectStore';
import { makeLayer, makeProject } from '../projectFixtures';
import { renderDialog } from '../renderDialog';

function mountEditor(opts?: Parameters<typeof renderDialog>[1]) {
  const layer = makeLayer({ id: 'layer-1', name: 'Test Layer' });
  useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
  return renderDialog(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />, opts);
}

describe('renderDialog', () => {
  it('finds the dialog by its English name in the dark theme', () => {
    const { dialog } = mountEditor();
    expect(dialog()).toHaveAccessibleName('Cut settings');
    expect(document.documentElement.dataset.theme).toBe('dark');
  });

  it('switches to German and the light theme', async () => {
    await ensureLocaleLoaded('de');
    const { dialog } = mountEditor({ locale: 'de', theme: 'light' });
    expect(dialog()).toHaveAccessibleName('Schnitteinstellungen');
    expect(document.documentElement.dataset.theme).toBe('light');
  });

  it('restores English and the original theme after the previous test', () => {
    expect(i18n.language).toBe('en');
    expect(document.documentElement.dataset.theme).not.toBe('light');
  });
});
