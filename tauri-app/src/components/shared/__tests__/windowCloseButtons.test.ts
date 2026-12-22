import { describe, expect, it } from 'vitest';

const sources = import.meta.glob<string>('../../**/*.tsx', { query: '?raw', import: 'default', eager: true });

// Close buttons that do more than repeat the X in the title bar.
const KEPT: Record<string, number> = {
  // The guided next step after placing the pattern.
  'CameraAlignmentDialog.tsx': 1,
  // The last step of the wizard.
  'BslHeightWizard.tsx': 1,
  // The safe answer beside "Continue anyway".
  'PreflightDialog.tsx': 1,
};

describe('windows drawn by the shared frame', () => {
  const windows = Object.entries(sources).filter(([path, source]) =>
    !path.includes('__tests__')
    && !path.endsWith('/MovableResizableDialogFrame.tsx')
    && source.includes('<MovableResizableDialogFrame'));

  it('finds the windows', () => {
    expect(windows.length).toBeGreaterThan(30);
  });

  it.each(windows)('%s has no close button of its own beside the one in the title bar', (path, source) => {
    const name = path.split('/').pop()!;
    expect(source.match(/['"`]common\.close['"`]/g)?.length ?? 0).toBe(KEPT[name] ?? 0);
  });
});
