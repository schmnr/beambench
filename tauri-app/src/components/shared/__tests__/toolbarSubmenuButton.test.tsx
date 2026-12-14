import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { ToolbarSubmenuButton, type SubmenuItem } from '../ToolbarSubmenuButton';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const items: SubmenuItem[] = [
  { id: 'rect', icon: <svg aria-hidden="true" />, label: 'Rectangle' },
  { id: 'ellipse', icon: <svg aria-hidden="true" />, label: 'Ellipse' },
  { id: 'star', icon: <svg aria-hidden="true" />, label: 'Star' },
];

function setup(activeItemId = 'ellipse', isToolActive = false) {
  const onSelect = vi.fn();
  render(<ToolbarSubmenuButton items={items} activeItemId={activeItemId} onSelect={onSelect} isToolActive={isToolActive} size="rail" />);
  const trigger = screen.getByRole('button', { name: items.find((i) => i.id === activeItemId)!.label });
  return { onSelect, trigger };
}

const menu = () => screen.getByRole('menu');
const menuItems = () => within(menu()).getAllByRole('menuitemradio');

describe('ToolbarSubmenuButton pointer path (unchanged)', () => {
  it('a short click arms the last shape and opens nothing', () => {
    const { onSelect, trigger } = setup();
    fireEvent.pointerDown(trigger);
    fireEvent.pointerUp(trigger);
    fireEvent.click(trigger, { detail: 1 });
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(onSelect).toHaveBeenCalledWith('ellipse');
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('a 300 ms long press opens the flyout without arming', () => {
    vi.useFakeTimers();
    const { onSelect, trigger } = setup();
    fireEvent.pointerDown(trigger);
    act(() => { vi.advanceTimersByTime(299); });
    expect(screen.queryByRole('menu')).toBeNull();
    act(() => { vi.advanceTimersByTime(1); });
    expect(menu()).toBeInTheDocument();
    fireEvent.pointerUp(trigger);
    expect(onSelect).not.toHaveBeenCalled();
  });

  it('the corner mark opens the flyout on click', () => {
    const { onSelect, trigger } = setup();
    const mark = screen.getByTestId('shape-flyout-mark');
    expect(trigger).toContainElement(mark);
    fireEvent.pointerDown(mark);
    fireEvent.pointerUp(mark);
    fireEvent.click(mark);
    expect(menu()).toBeInTheDocument();
    expect(onSelect).not.toHaveBeenCalled();
  });

  it('clicking a flyout item arms it and closes', () => {
    const { onSelect } = setup();
    fireEvent.click(screen.getByTestId('shape-flyout-mark'));
    fireEvent.click(within(menu()).getByRole('menuitemradio', { name: 'Star' }));
    expect(onSelect).toHaveBeenCalledWith('star');
    expect(screen.queryByRole('menu')).toBeNull();
  });
});

describe('ToolbarSubmenuButton states', () => {
  it('pressed while any of its shapes is the armed tool', () => {
    const { trigger } = setup('rect', true);
    expect(trigger).toHaveAttribute('aria-pressed', 'true');
    expect(trigger).toHaveAttribute('aria-haspopup', 'menu');
    expect(trigger).toHaveAttribute('aria-expanded', 'false');
  });

  it('not pressed otherwise', () => {
    const { trigger } = setup('rect', false);
    expect(trigger).toHaveAttribute('aria-pressed', 'false');
  });

  it('the flyout is a menu labelled by the trigger, the last shape checked', () => {
    const { trigger } = setup('ellipse');
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    expect(trigger).toHaveAttribute('aria-expanded', 'true');
    expect(menu()).toHaveAttribute('aria-labelledby', trigger.id);
    expect(menuItems().map((i) => i.getAttribute('aria-checked'))).toEqual(['false', 'true', 'false']);
  });
});

describe('ToolbarSubmenuButton keyboard path', () => {
  it('Enter and Space arm the last shape like a click, without opening', () => {
    const { onSelect, trigger } = setup();
    fireEvent.keyDown(trigger, { key: 'Enter' });
    fireEvent.keyDown(trigger, { key: ' ' });
    expect(onSelect.mock.calls).toEqual([['ellipse'], ['ellipse']]);
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('an assistive-technology click (detail 0) arms the last shape', () => {
    const { onSelect, trigger } = setup();
    fireEvent.click(trigger, { detail: 0 });
    expect(onSelect).toHaveBeenCalledWith('ellipse');
  });

  it('ArrowRight opens and focuses the armed shape', () => {
    const { trigger } = setup('ellipse');
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(within(menu()).getByRole('menuitemradio', { name: 'Ellipse' }));
  });

  it('Alt+ArrowDown opens and focuses the armed shape', () => {
    const { trigger } = setup('star');
    fireEvent.keyDown(trigger, { key: 'ArrowDown', altKey: true });
    expect(document.activeElement).toBe(within(menu()).getByRole('menuitemradio', { name: 'Star' }));
  });

  it('a plain ArrowDown on the trigger does not open the flyout', () => {
    const { trigger } = setup();
    fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('arrows wrap, Home and End jump, Enter arms, closes and returns focus', () => {
    const { onSelect, trigger } = setup('ellipse');
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    const [rect, ellipse, star] = menuItems();
    fireEvent.keyDown(ellipse, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(star);
    fireEvent.keyDown(star, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(rect);
    fireEvent.keyDown(rect, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(star);
    fireEvent.keyDown(star, { key: 'Home' });
    expect(document.activeElement).toBe(rect);
    fireEvent.keyDown(rect, { key: 'End' });
    expect(document.activeElement).toBe(star);
    fireEvent.keyDown(star, { key: 'Enter' });
    expect(onSelect).toHaveBeenCalledWith('star');
    expect(screen.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it('Space arms the focused shape', () => {
    const { onSelect, trigger } = setup('ellipse');
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    fireEvent.keyDown(menuItems()[0], { key: ' ' });
    expect(onSelect).toHaveBeenCalledWith('rect');
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('Escape closes without arming and returns focus, and does not reach the app', () => {
    const appKeys = vi.fn();
    window.addEventListener('keydown', appKeys);
    const { onSelect, trigger } = setup('ellipse');
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    fireEvent.keyDown(menuItems()[1], { key: 'Escape' });
    window.removeEventListener('keydown', appKeys);
    expect(screen.queryByRole('menu')).toBeNull();
    expect(onSelect).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(trigger);
    expect(appKeys).not.toHaveBeenCalled();
  });

  it('ArrowLeft closes and returns focus to the trigger', () => {
    const { trigger } = setup('ellipse');
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    fireEvent.keyDown(menuItems()[1], { key: 'ArrowLeft' });
    expect(screen.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it('keys the flyout does not handle stay in the flyout (no nudge or delete), modifier chords pass', () => {
    const appKeys = vi.fn();
    window.addEventListener('keydown', appKeys);
    try {
      const { trigger, onSelect } = setup('ellipse');
      fireEvent.keyDown(trigger, { key: 'ArrowRight' });
      const row = menuItems()[1];
      fireEvent.keyDown(row, { key: 'ArrowRight' });
      fireEvent.keyDown(row, { key: 'Delete' });
      fireEvent.keyDown(row, { key: 'x' });
      expect(appKeys).not.toHaveBeenCalled();
      expect(menu()).toBeInTheDocument();
      expect(onSelect).not.toHaveBeenCalled();
      fireEvent.keyDown(row, { key: 's', ctrlKey: true });
      expect(appKeys).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', appKeys);
    }
  });

  it('the trigger shows a 20 px rail icon, rows keep the 16 px icon', () => {
    const onSelect = vi.fn();
    render(
      <ToolbarSubmenuButton
        items={[{ id: 'a', label: 'A', icon: <svg data-testid="row-a" />, railIcon: <svg data-testid="rail-a" /> }]}
        activeItemId="a"
        onSelect={onSelect}
        isToolActive={false}
        size="rail"
      />,
    );
    const trigger = screen.getByRole('button', { name: 'A' });
    expect(within(trigger).getByTestId('rail-a')).toBeInTheDocument();
    expect(within(trigger).queryByTestId('row-a')).toBeNull();
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    expect(within(menu()).getByTestId('row-a')).toBeInTheDocument();
  });
});
