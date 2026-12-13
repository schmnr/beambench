import { describe, expect, it } from 'vitest';
import { G3_ICON_BTN } from '../g3Ui';

describe('G3_ICON_BTN', () => {
  it('is a square as wide as the control height without relying on aspect-ratio', () => {
    const classes = G3_ICON_BTN.split(/\s+/);
    expect(classes).toContain('h-bb-control');
    expect(classes).toContain('w-bb-control');
    expect(classes).not.toContain('aspect-square');
  });
});
