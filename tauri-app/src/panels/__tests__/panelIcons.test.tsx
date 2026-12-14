import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { PANEL_REGISTRY } from '../panelRegistry';
import { PANEL_TAB_ICONS, panelTabIcon } from '../panelIcons';

describe('panel tab icons', () => {
  it('maps every registered panel to one icon', () => {
    expect(Object.keys(PANEL_TAB_ICONS).sort()).toEqual(PANEL_REGISTRY.map((panel) => panel.id).sort());
  });

  it('draws a 16 px icon for a panel and its extra instances, and nothing for an unknown id', () => {
    const { container } = render(<>{panelTabIcon('console::2')}</>);
    expect(container.querySelector('svg')?.getAttribute('width')).toBe('16');
    expect(panelTabIcon('unknown_panel')).toBeUndefined();
  });
});
