import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { TabBar, tabButtonClass } from '../TabBar';

afterEach(cleanup);

const Icon = () => <svg data-testid="tab-icon" />;

function setup(extra: Partial<React.ComponentProps<typeof TabBar>> = {}) {
  const handlers = { onTabChange: vi.fn(), onTabDragStart: vi.fn(), onTabContextMenu: vi.fn() };
  render(
    <TabBar
      tabs={[
        { id: 'a', label: 'Layers', icon: <Icon /> },
        { id: 'b', label: 'Notes' },
      ]}
      activeTab="a"
      {...handlers}
      {...extra}
    />,
  );
  return handlers;
}

describe('TabBar', () => {
  it('draws an optional icon before the label; the tab name stays the label', () => {
    setup();
    const layers = screen.getByRole('tab', { name: 'Layers' });
    const icon = within(layers).getByTestId('tab-icon');
    expect(icon.parentElement).toHaveAttribute('aria-hidden', 'true');
    expect(layers).toHaveTextContent('Layers');
    const notes = screen.getByRole('tab', { name: 'Notes' });
    expect(within(notes).queryByTestId('tab-icon')).toBeNull();
    expect(notes.textContent).toBe('Notes');
  });

  it('finishes a quick grab scroll on release and ignores cancelled pointers', () => {
    setup();
    const strip = screen.getByRole('tablist');
    strip.setPointerCapture = vi.fn();
    const pointer = (type: string, clientX: number) => {
      const event = new MouseEvent(type, { bubbles: true, clientX });
      Object.defineProperty(event, 'pointerId', { value: 1 });
      fireEvent(strip, event);
    };
    pointer('pointerdown', 80);
    pointer('pointerup', 40);
    expect(strip.scrollLeft).toBe(40);
    pointer('pointerdown', 80);
    pointer('pointercancel', 40);
    pointer('pointermove', 20);
    expect(strip.scrollLeft).toBe(40);
  });

  it('keeps the drag, click and context menu handlers on the tab element', () => {
    const { onTabChange, onTabDragStart, onTabContextMenu } = setup();
    const notes = screen.getByRole('tab', { name: 'Notes' });
    fireEvent.mouseDown(notes, { button: 0 });
    expect(onTabDragStart).toHaveBeenCalledWith('b', expect.anything());
    fireEvent.mouseDown(notes, { button: 2 });
    expect(onTabDragStart).toHaveBeenCalledTimes(1);
    fireEvent.click(notes);
    expect(onTabChange).toHaveBeenCalledWith('b');
    fireEvent.contextMenu(notes);
    expect(onTabContextMenu).toHaveBeenCalledWith('b', expect.anything());
  });

  it('marks the active tab selected and shows the drop indicator', () => {
    setup({ dropInsertIndex: 1 });
    expect(screen.getByRole('tab', { name: 'Layers' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('tab', { name: 'Notes' })).toHaveAttribute('aria-selected', 'false');
    expect(screen.getByTestId('drop-indicator')).toBeInTheDocument();
  });

  it('strip has no bottom border or background of its own and scrolls when it overflows', () => {
    setup();
    const strip = screen.getByTestId('tab-bar');
    expect(strip.className).not.toMatch(/\bborder-b\b|\bbg-bb-panel\b/);
    expect(strip.className).toContain('overflow-x-auto');
  });

  it('exports the tab look so a differently laid out tab strip can share it', () => {
    setup();
    expect(screen.getByRole('tab', { name: 'Layers' }).className).toBe(`${tabButtonClass(true)} whitespace-nowrap`);
    expect(screen.getByRole('tab', { name: 'Notes' }).className).toBe(`${tabButtonClass(false)} whitespace-nowrap`);
    expect(tabButtonClass(true)).toContain('bg-bb-surface-2');
    expect(tabButtonClass(false)).toContain('text-bb-text-muted');
  });
});
