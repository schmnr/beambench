import { describe, expect, it } from 'vitest';
import g3UiSource from '../../machine/g3Ui.ts?raw';

const shared = import.meta.glob('../*.{ts,tsx}', { eager: true, query: '?raw', import: 'default' }) as Record<string, string>;

describe('shared parts appearance', () => {
  it('finds the shared parts', () => {
    expect(Object.keys(shared).length).toBeGreaterThan(20);
  });

  it('shared parts carry no uppercase headings', () => {
    for (const [path, src] of Object.entries(shared)) expect(src, path).not.toMatch(/\buppercase\b|tracking-\[0\.|tracking-wider/);
  });

  it('shared parts use the one global focus style', () => {
    for (const [path, src] of Object.entries(shared)) expect(src, path).not.toMatch(/focus(-visible)?:ring-/);
  });

  it('shared parts use the radius scale', () => {
    for (const [path, src] of Object.entries(shared)) expect(src, path).not.toMatch(/\brounded(-(sm|md|lg|xl))?(?![-\w[])/);
  });

  it('inspector cards have no accent border or gradient', async () => {
    const a = await import('../panelAppearance');
    expect(a.INSPECTOR_CARD_CLASS).not.toContain('border-bb-accent');
    expect(a.INSPECTOR_TITLE_BAR_CLASS).not.toContain('gradient');
  });

  it('G3 card styles follow the same rules', () => {
    const constants = g3UiSource.split('export const G3ResultsSlot')[0];
    expect(constants).not.toMatch(/\buppercase\b|tracking-wider|focus(-visible)?:ring-/);
    expect(constants).not.toMatch(/\brounded(-(sm|md|lg|xl))?(?![-\w[])/);
  });
});
