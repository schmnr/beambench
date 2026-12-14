import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { Select } from '../Select';
import { MovableResizableDialogFrame } from '../MovableResizableDialogFrame';
import { chooseOption } from '../../../test-utils/selectHelpers';

const opts = [
  { value: 'a', label: 'Alpha' },
  { value: 'b', label: 'Beta' },
  { value: 'c', label: 'Bravo' },
  { value: 'd', label: 'Delta' },
];

const shown = (el: HTMLElement) => el.querySelector("span > span")!.textContent;

function setup(props: Partial<React.ComponentProps<typeof Select>> = {}) {
  const onChange = vi.fn();
  render(<Select label="Port" value="a" options={opts} onChange={onChange} {...props} />);
  return { onChange, trigger: screen.getByRole('combobox', { name: 'Port' }) };
}

const originalInnerWidth = Object.getOwnPropertyDescriptor(window, 'innerWidth');
const originalInnerHeight = Object.getOwnPropertyDescriptor(window, 'innerHeight');

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.useRealTimers();
  // Some tests pin the viewport size; put the real values back so nothing leaks.
  if (originalInnerWidth) Object.defineProperty(window, 'innerWidth', originalInnerWidth);
  if (originalInnerHeight) Object.defineProperty(window, 'innerHeight', originalInnerHeight);
});

describe('Select', () => {
  it('renders a combobox named by the label showing the selected label', () => {
    const { trigger } = setup({ value: 'b' });
    expect(trigger.getAttribute('aria-haspopup')).toBe('listbox');
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
    expect(shown(trigger)).toBe('Beta');
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('puts an optional test id on the trigger and none without it', () => {
    const { trigger } = setup({ testId: 'port-select' });
    expect(screen.getByTestId('port-select')).toBe(trigger);
    cleanup();
    const plain = setup().trigger;
    expect(plain.hasAttribute('data-testid')).toBe(false);
  });

  it('is described by an optional element and by nothing without it', () => {
    render(<p id="port-help">Pick the serial port.</p>);
    const { trigger } = setup({ describedBy: 'port-help' });
    expect(trigger.getAttribute('aria-describedby')).toBe('port-help');
    cleanup();
    expect(setup().trigger.hasAttribute('aria-describedby')).toBe(false);
  });

  it('draws the trigger edge with the 3:1 field-border token like other form controls', () => {
    const { trigger } = setup();
    expect(trigger.className).toContain('rgb(var(--bb-control-border))');
    expect(trigger.className).not.toContain('bb-button-border');
  });

  it('opens on click into a portal on document.body and marks the selected option', () => {
    const { trigger } = setup({ value: 'b' });
    fireEvent.click(trigger);
    const list = screen.getByRole('listbox');
    expect(list.parentElement).toBe(document.body);
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByRole('option', { name: 'Beta' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('option', { name: 'Alpha' }).getAttribute('aria-selected')).toBe('false');
  });

  it.each(['Enter', ' ', 'ArrowDown', 'ArrowUp'])('opens on %j', (key) => {
    const { trigger } = setup();
    fireEvent.keyDown(trigger, { key });
    expect(screen.getByRole('listbox')).not.toBeNull();
  });

  it('moves the active option with arrows without choosing', () => {
    const { trigger, onChange } = setup();
    fireEvent.click(trigger);
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Alpha' }).id);
    fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Beta' }).id);
    fireEvent.keyDown(trigger, { key: 'ArrowUp' });
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Alpha' }).id);
    expect(onChange).not.toHaveBeenCalled();
  });

  it('jumps with Home and End', () => {
    const { trigger } = setup({ value: 'b' });
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'End' });
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Delta' }).id);
    fireEvent.keyDown(trigger, { key: 'Home' });
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Alpha' }).id);
  });

  it('chooses with Enter', () => {
    const { trigger, onChange } = setup();
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    fireEvent.keyDown(trigger, { key: 'Enter' });
    expect(onChange).toHaveBeenCalledWith('b');
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('chooses with Space', () => {
    const { trigger, onChange } = setup();
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'End' });
    fireEvent.keyDown(trigger, { key: ' ' });
    expect(onChange).toHaveBeenCalledWith('d');
  });

  it('closes on Escape without choosing and returns focus to the trigger', () => {
    const { trigger, onChange } = setup();
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    fireEvent.keyDown(trigger, { key: 'Escape' });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(trigger);
  });

  it('closes on Tab without choosing', () => {
    const { trigger, onChange } = setup();
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    fireEvent.keyDown(trigger, { key: 'Tab' });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it('typing letters jumps to the next option starting with them, buffer resets after 500ms', () => {
    vi.useFakeTimers();
    const { trigger } = setup();
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'b' });
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Beta' }).id);
    fireEvent.keyDown(trigger, { key: 'r' });
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Bravo' }).id);
    act(() => { vi.advanceTimersByTime(600); });
    fireEvent.keyDown(trigger, { key: 'd' });
    expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Delta' }).id);
  });

  it('closes when clicking outside', () => {
    const { trigger } = setup();
    fireEvent.click(trigger);
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('keeps the list open on pointer interaction inside it and makes the hovered option active', () => {
    const { trigger } = setup();
    fireEvent.click(trigger);
    const delta = screen.getByRole('option', { name: 'Delta' });
    fireEvent.mouseDown(delta);
    expect(screen.getByRole('listbox')).not.toBeNull();
    fireEvent.mouseMove(delta);
    expect(trigger.getAttribute('aria-activedescendant')).toBe(delta.id);
  });

  it('chooses an option on click', () => {
    const { trigger, onChange } = setup();
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole('option', { name: 'Delta' }));
    expect(onChange).toHaveBeenCalledWith('d');
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('closes on window resize and on ancestor scroll', () => {
    const { trigger } = setup();
    fireEvent.click(trigger);
    fireEvent(window, new Event('resize'));
    expect(screen.queryByRole('listbox')).toBeNull();
    fireEvent.click(trigger);
    fireEvent.scroll(document.body);
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('closes when the document or a scrolling ancestor of the trigger scrolls', () => {
    const onChange = vi.fn();
    render(
      <div data-testid="scroller" style={{ overflow: 'auto' }}>
        <Select label="Port" value="a" options={opts} onChange={onChange} />
      </div>,
    );
    const trigger = screen.getByRole('combobox', { name: 'Port' });
    fireEvent.click(trigger);
    fireEvent.scroll(screen.getByTestId('scroller'));
    expect(screen.queryByRole('listbox')).toBeNull();
    fireEvent.click(trigger);
    fireEvent.scroll(document);
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('stays open when an unrelated element scrolls', () => {
    const other = document.createElement('div');
    document.body.appendChild(other);
    try {
      const { trigger } = setup();
      fireEvent.click(trigger);
      fireEvent.scroll(other);
      expect(screen.getByRole('listbox')).not.toBeNull();
    } finally {
      other.remove();
    }
  });

  it('keeps keys it handles away from window-level shortcut listeners', () => {
    const onWindowKey = vi.fn();
    window.addEventListener('keydown', onWindowKey);
    try {
      const { trigger } = setup();
      fireEvent.keyDown(trigger, { key: 'ArrowDown' });
      expect(screen.getByRole('listbox')).not.toBeNull();
      for (const key of ['ArrowDown', 'ArrowUp', 'Home', 'End', 'd']) {
        fireEvent.keyDown(trigger, { key });
      }
      fireEvent.keyDown(trigger, { key: 'Enter' });
      expect(screen.queryByRole('listbox')).toBeNull();
      fireEvent.keyDown(trigger, { key: ' ' });
      fireEvent.keyDown(trigger, { key: 'Escape' });
      fireEvent.keyDown(trigger, { key: 'Enter' });
      fireEvent.keyDown(trigger, { key: 'Tab' });
      expect(screen.queryByRole('listbox')).toBeNull();
      expect(onWindowKey).not.toHaveBeenCalled();
      // A key the closed trigger does not use still reaches the app.
      fireEvent.keyDown(trigger, { key: 'Delete' });
      expect(onWindowKey).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', onWindowKey);
    }
  });

  it('while open, keys it does not handle stay in the list (no nudge, delete or reorder), modifier chords pass', () => {
    const onWindowKey = vi.fn();
    window.addEventListener('keydown', onWindowKey);
    try {
      const { trigger, onChange } = setup();
      fireEvent.click(trigger);
      for (const key of ['ArrowLeft', 'ArrowRight', 'Delete', 'Backspace', 'PageUp', 'PageDown', 'F2']) {
        fireEvent.keyDown(trigger, { key });
      }
      expect(onWindowKey).not.toHaveBeenCalled();
      expect(screen.getByRole('listbox')).not.toBeNull();
      expect(onChange).not.toHaveBeenCalled();
      fireEvent.keyDown(trigger, { key: 's', ctrlKey: true });
      fireEvent.keyDown(trigger, { key: 'z', metaKey: true });
      expect(onWindowKey).toHaveBeenCalledTimes(2);
    } finally {
      window.removeEventListener('keydown', onWindowKey);
    }
  });

  it('does not close on scroll inside its own list', () => {
    const { trigger } = setup();
    fireEvent.click(trigger);
    fireEvent.scroll(screen.getByRole('listbox'));
    expect(screen.getByRole('listbox')).not.toBeNull();
  });

  it('opens upward when there is no room below', () => {
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      top: 740, bottom: 768, left: 100, right: 260, width: 160, height: 28, x: 100, y: 740, toJSON() {},
    });
    Object.defineProperty(window, 'innerHeight', { value: 768, configurable: true });
    render(<Select label="Port2" value="a" options={opts} onChange={() => {}} />);
    fireEvent.click(screen.getByRole('combobox', { name: 'Port2' }));
    expect(parseFloat(screen.getByRole('listbox').style.bottom)).toBeGreaterThan(0);
  });

  it('opens downward with room below', () => {
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      top: 100, bottom: 128, left: 100, right: 260, width: 160, height: 28, x: 100, y: 100, toJSON() {},
    });
    Object.defineProperty(window, 'innerHeight', { value: 768, configurable: true });
    const { trigger } = setup();
    fireEvent.click(trigger);
    expect(screen.getByRole('listbox').style.top).not.toBe('');
  });

  it('caps the list height at 280px so it scrolls internally', () => {
    const { trigger } = setup();
    fireEvent.click(trigger);
    expect(screen.getByRole('listbox').style.maxHeight).toBe('280px');
  });

  it('does nothing when disabled', () => {
    const { trigger } = setup({ disabled: true });
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect((trigger as HTMLButtonElement).disabled).toBe(true);
  });

  it('shows the raw value when it is not in options', () => {
    const { trigger } = setup({ value: 'zzz' });
    expect(shown(trigger)).toBe('zzz');
    fireEvent.click(trigger);
    expect(screen.getAllByRole('option')).toHaveLength(4);
  });

  it('survives an empty options list', () => {
    const { trigger, onChange } = setup({ options: [] });
    fireEvent.click(trigger);
    expect(screen.getByRole('listbox')).not.toBeNull();
    fireEvent.keyDown(trigger, { key: 'Enter' });
    expect(onChange).not.toHaveBeenCalled();
  });

  it('chooseOption helper picks by name', async () => {
    const onChange = vi.fn();
    render(<Select label="Port" value="a" options={opts} onChange={onChange} />);
    await chooseOption('Port', 'Bravo');
    expect(onChange).toHaveBeenCalledWith('c');
  });

  it('Escape closes only the list inside a dialog, not the dialog', () => {
    const onRequestClose = vi.fn();
    render(
      <MovableResizableDialogFrame title="Dlg" titleId="dlg-title" initialWidth={400} initialHeight={300} minWidth={200} minHeight={150} footer={null} onRequestClose={onRequestClose}>
        <Select label="Port" value="a" options={opts} onChange={() => {}} />
      </MovableResizableDialogFrame>,
    );
    const trigger = screen.getByRole('combobox', { name: 'Port' });
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, { key: 'Escape' });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(onRequestClose).not.toHaveBeenCalled();
    fireEvent.keyDown(trigger, { key: 'Escape' });
    expect(onRequestClose).toHaveBeenCalledTimes(1);
  });

  it('clicking an option inside a dialog does not close the dialog', () => {
    const onRequestClose = vi.fn();
    render(
      <MovableResizableDialogFrame title="Dlg" titleId="dlg-title" initialWidth={400} initialHeight={300} minWidth={200} minHeight={150} footer={null} onRequestClose={onRequestClose} closeOnBackdropClick>
        <Select label="Port" value="a" options={opts} onChange={() => {}} />
      </MovableResizableDialogFrame>,
    );
    fireEvent.click(screen.getByRole('combobox', { name: 'Port' }));
    fireEvent.click(screen.getByRole('option', { name: 'Beta' }));
    expect(onRequestClose).not.toHaveBeenCalled();
  });

  it('focuses the trigger on a mouse open so Escape closes only the list inside a dialog', () => {
    const onRequestClose = vi.fn();
    render(
      <MovableResizableDialogFrame title="Dlg" titleId="dlg-title" initialWidth={400} initialHeight={300} minWidth={200} minHeight={150} footer={null} onRequestClose={onRequestClose}>
        <Select label="Port" value="a" options={opts} onChange={() => {}} />
      </MovableResizableDialogFrame>,
    );
    const trigger = screen.getByRole('combobox', { name: 'Port' });
    fireEvent.click(trigger);
    expect(document.activeElement).toBe(trigger);
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(onRequestClose).not.toHaveBeenCalled();
  });

  it('keeps a wide list inside the right edge of the viewport', () => {
    Object.defineProperty(window, 'innerWidth', { value: 800, configurable: true });
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      const isList = this.getAttribute('role') === 'listbox';
      const width = isList ? 300 : 100;
      return { top: 100, bottom: 128, left: 700, right: 700 + width, width, height: 28, x: 700, y: 100, toJSON() {} };
    });
    const { trigger } = setup();
    fireEvent.click(trigger);
    const list = screen.getByRole('listbox');
    expect(parseFloat(list.style.left)).toBeLessThanOrEqual(800 - 300 - 8);
    expect(list.style.maxWidth).toBe('784px');
  });

  it('does not let presses inside the list reach native document or window outside-click handlers', () => {
    const onDocPointer = vi.fn();
    const onDocMouse = vi.fn();
    const onWinPointer = vi.fn();
    document.addEventListener('pointerdown', onDocPointer);
    document.addEventListener('mousedown', onDocMouse);
    window.addEventListener('pointerdown', onWinPointer);
    try {
      const { trigger, onChange } = setup();
      fireEvent.click(trigger);
      const option = screen.getByRole('option', { name: 'Beta' });
      fireEvent.pointerDown(option);
      fireEvent.mouseDown(option);
      fireEvent.click(option);
      expect(onChange).toHaveBeenCalledWith('b');
      expect(onDocPointer).not.toHaveBeenCalled();
      expect(onDocMouse).not.toHaveBeenCalled();
      expect(onWinPointer).not.toHaveBeenCalled();
    } finally {
      document.removeEventListener('pointerdown', onDocPointer);
      document.removeEventListener('mousedown', onDocMouse);
      window.removeEventListener('pointerdown', onWinPointer);
    }
  });

  it('closes an open list when it becomes disabled', () => {
    const onChange = vi.fn();
    const { rerender } = render(<Select label="Port" value="a" options={opts} onChange={onChange} />);
    fireEvent.click(screen.getByRole('combobox', { name: 'Port' }));
    expect(screen.getByRole('listbox')).not.toBeNull();
    rerender(<Select label="Port" value="a" options={opts} onChange={onChange} disabled />);
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('hideLabel keeps the label as the accessible name but hides it visually', () => {
    const { trigger } = setup({ hideLabel: true });
    const label = document.getElementById(trigger.getAttribute('aria-labelledby') ?? '');
    expect(label?.textContent).toBe('Port');
    expect(label?.className).toContain('sr-only');
  });

  it('truncateLabel lets a long visible label shrink and truncate beside the trigger', () => {
    const { trigger } = setup({ truncateLabel: true });
    const label = document.getElementById(trigger.getAttribute('aria-labelledby') ?? '')!;
    expect(label.className).toContain('truncate');
    expect(label.className).toContain('min-w-0');
    expect(label.className).not.toContain('shrink-0');
    expect(label.parentElement!.className).toContain('min-w-0');
    expect(label.parentElement!.className).toContain('flex-1');
    expect(trigger.className).toContain('shrink-0');
  });

  it('shows the label by default', () => {
    const { trigger } = setup();
    const label = document.getElementById(trigger.getAttribute('aria-labelledby') ?? '');
    expect(label?.className).not.toContain('sr-only');
  });

  describe('per-option disabled state and secondary text', () => {
    const withDisabled = [
      { value: 'a', label: 'Alpha' },
      { value: 'b', label: 'Beta', disabled: true, secondary: 'Unsupported' },
      { value: 'c', label: 'Bravo' },
      { value: 'd', label: 'Delta', disabled: true },
    ];

    it('marks a disabled option aria-disabled and names it with its secondary text', () => {
      const { trigger } = setup({ options: withDisabled });
      fireEvent.click(trigger);
      const beta = screen.getByRole('option', { name: 'Beta · Unsupported' });
      expect(beta.getAttribute('aria-disabled')).toBe('true');
      expect(screen.getByRole('option', { name: 'Alpha' }).getAttribute('aria-disabled')).toBeNull();
    });

    it('a disabled option cannot be chosen by click', () => {
      const { trigger, onChange } = setup({ options: withDisabled });
      fireEvent.click(trigger);
      fireEvent.click(screen.getByRole('option', { name: 'Beta · Unsupported' }));
      expect(onChange).not.toHaveBeenCalled();
      expect(screen.getByRole('listbox')).not.toBeNull();
    });

    it('arrow keys, Home and End skip disabled options', () => {
      const { trigger, onChange } = setup({ options: withDisabled });
      fireEvent.click(trigger);
      fireEvent.keyDown(trigger, { key: 'ArrowDown' });
      expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Bravo' }).id);
      fireEvent.keyDown(trigger, { key: 'ArrowDown' });
      expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Bravo' }).id);
      fireEvent.keyDown(trigger, { key: 'ArrowUp' });
      expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Alpha' }).id);
      fireEvent.keyDown(trigger, { key: 'End' });
      expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Bravo' }).id);
      fireEvent.keyDown(trigger, { key: 'Enter' });
      expect(onChange).toHaveBeenCalledWith('c');
    });

    it('Home skips a disabled first option', () => {
      const { trigger } = setup({ value: 'c', options: [{ value: 'a', label: 'Alpha', disabled: true }, ...opts.slice(1)] });
      fireEvent.click(trigger);
      fireEvent.keyDown(trigger, { key: 'Home' });
      expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Beta' }).id);
    });

    it('typeahead skips disabled options', () => {
      const { trigger } = setup({ options: withDisabled });
      fireEvent.click(trigger);
      fireEvent.keyDown(trigger, { key: 'b' });
      expect(trigger.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { name: 'Bravo' }).id);
    });

    it('a selected disabled option still shows as selected, and Enter on it changes nothing', () => {
      const { trigger, onChange } = setup({ value: 'b', options: withDisabled });
      expect(shown(trigger)).toBe('Beta · Unsupported');
      fireEvent.click(trigger);
      expect(screen.getByRole('option', { name: 'Beta · Unsupported' }).getAttribute('aria-selected')).toBe('true');
      fireEvent.keyDown(trigger, { key: 'Enter' });
      expect(onChange).not.toHaveBeenCalled();
    });

    it('an option with secondary text but not disabled can be chosen', () => {
      const { trigger, onChange } = setup({ options: [{ value: 'a', label: 'Alpha' }, { value: 'b', label: 'Beta', secondary: 'Note' }] });
      fireEvent.click(trigger);
      fireEvent.click(screen.getByRole('option', { name: 'Beta · Note' }));
      expect(onChange).toHaveBeenCalledWith('b');
    });
  });

  describe('option adornment', () => {
    const dot = (color: string) => <span data-testid={`dot-${color}`} />;
    const adorned = [
      { value: 'a', label: 'Alpha', adornment: dot('red') },
      { value: 'b', label: 'Beta', adornment: dot('green') },
      { value: 'c', label: 'Bravo' },
    ];

    it('shows each adornment before its option label in the list, without changing its name', () => {
      const { trigger } = setup({ options: adorned });
      fireEvent.click(trigger);
      const alpha = screen.getByRole('option', { name: 'Alpha' });
      expect(alpha.firstElementChild?.querySelector('[data-testid="dot-red"]')).not.toBeNull();
      expect(screen.getByRole('option', { name: 'Beta' }).querySelector('[data-testid="dot-green"]')).not.toBeNull();
      expect(screen.getByRole('option', { name: 'Bravo' }).querySelector('[data-testid^="dot-"]')).toBeNull();
    });

    it('shows the selected option\'s adornment in the trigger, and the shown label is unchanged', () => {
      const { trigger } = setup({ value: 'b', options: adorned });
      expect(trigger.querySelector('[data-testid="dot-green"]')).not.toBeNull();
      expect(trigger.querySelector('[data-testid="dot-red"]')).toBeNull();
      expect(shown(trigger)).toBe('Beta');
    });

    it('an option without an adornment shows none in the trigger', () => {
      const { trigger } = setup({ value: 'c', options: adorned });
      expect(trigger.querySelector('[data-testid^="dot-"]')).toBeNull();
    });

    it('without adornments the trigger and options render exactly as before', () => {
      const { trigger } = setup({ value: 'b' });
      const before = trigger.innerHTML;
      fireEvent.click(trigger);
      const optionHtml = screen.getByRole('option', { name: 'Beta' }).innerHTML;
      cleanup();
      const again = setup({ value: 'b', options: opts.map((o) => ({ ...o, adornment: undefined })) });
      expect(again.trigger.innerHTML).toBe(before);
      fireEvent.click(again.trigger);
      expect(screen.getByRole('option', { name: 'Beta' }).innerHTML).toBe(optionHtml);
    });
  });

  describe('picking the value already selected', () => {
    it('does not call onChange for a mouse pick of the current value, but still closes and refocuses', () => {
      const { trigger, onChange } = setup({ value: 'b' });
      fireEvent.click(trigger);
      fireEvent.click(screen.getByRole('option', { name: 'Beta' }));
      expect(onChange).not.toHaveBeenCalled();
      expect(screen.queryByRole('listbox')).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });

    it('does not call onChange for a keyboard pick of the current value, but still closes and refocuses', () => {
      const { trigger, onChange } = setup({ value: 'b' });
      fireEvent.click(trigger);
      fireEvent.keyDown(trigger, { key: 'Enter' });
      expect(onChange).not.toHaveBeenCalled();
      expect(screen.queryByRole('listbox')).toBeNull();
      expect(document.activeElement).toBe(trigger);
      fireEvent.keyDown(trigger, { key: 'ArrowDown' });
      fireEvent.keyDown(trigger, { key: ' ' });
      expect(onChange).not.toHaveBeenCalled();
    });
  });

  describe('long option names', () => {
    const LONG = 'Engrave the walnut coaster set with the family crest, pass 2';
    const longOpts = [
      { value: 'short', label: 'Beta' },
      { value: 'long', label: LONG },
    ];

    /** jsdom has no layout: text wider than 100px (7px a character) is cut off. */
    function mockTextWidths() {
      vi.spyOn(Element.prototype, 'scrollWidth', 'get').mockImplementation(function (this: Element) {
        return (this.textContent?.length ?? 0) * 7;
      });
      vi.spyOn(Element.prototype, 'clientWidth', 'get').mockImplementation(() => 100);
    }

    it('uses a 60-character name', () => {
      expect(LONG).toHaveLength(60);
    });

    it('truncates the closed value and each option with an ellipsis', () => {
      const { trigger } = setup({ value: 'long', options: longOpts });
      const closed = trigger.querySelector('span > span')!;
      expect(closed.textContent).toBe(LONG);
      expect(closed.className).toContain('truncate');
      expect(closed.parentElement!.className).toContain('min-w-0');
      fireEvent.click(trigger);
      const option = screen.getByRole('option', { name: LONG });
      const label = option.querySelector('[data-option-label]')!;
      expect(label.className).toContain('truncate');
      expect(label.className).toContain('min-w-0');
    });

    it('shows the full closed value in a tooltip when it is cut off', () => {
      vi.useFakeTimers();
      mockTextWidths();
      const { trigger } = setup({ value: 'long', options: longOpts });
      fireEvent.mouseEnter(trigger);
      act(() => { vi.advanceTimersByTime(450); });
      expect(screen.getByRole('tooltip').textContent).toBe(LONG);
      fireEvent.mouseLeave(trigger);
      expect(screen.queryByRole('tooltip')).toBeNull();
    });

    it('drops the tooltip after a keyboard pick of a value that fits', () => {
      vi.useFakeTimers();
      mockTextWidths();
      // A real caller: the shown value follows the pick.
      function Stateful() {
        const [value, setValue] = useState('long');
        return <Select label="Port" value={value} options={longOpts} onChange={setValue} />;
      }
      render(<Stateful />);
      const trigger = screen.getByRole('combobox', { name: 'Port' });
      act(() => { trigger.focus(); });
      expect(screen.getByRole('tooltip').textContent).toBe(LONG);
      fireEvent.keyDown(trigger, { key: 'Enter' });
      fireEvent.keyDown(trigger, { key: 'Home' });
      fireEvent.keyDown(trigger, { key: 'Enter' });
      expect(trigger.querySelector('span > span')!.textContent).toBe('Beta');
      expect(document.activeElement).toBe(trigger);
      act(() => { vi.advanceTimersByTime(450); });
      expect(screen.queryByRole('tooltip')).toBeNull();
    });

    it('shows no tooltip for a closed value that fits', () => {
      vi.useFakeTimers();
      mockTextWidths();
      const { trigger } = setup({ value: 'short', options: longOpts });
      fireEvent.mouseEnter(trigger);
      act(() => { vi.advanceTimersByTime(450); });
      expect(screen.queryByRole('tooltip')).toBeNull();
    });

    it('shows the full text of a cut-off option in a tooltip and none for one that fits', () => {
      vi.useFakeTimers();
      mockTextWidths();
      const { trigger } = setup({ value: 'short', options: longOpts });
      fireEvent.click(trigger);
      const short = screen.getByRole('option', { name: 'Beta' });
      fireEvent.mouseEnter(short);
      act(() => { vi.advanceTimersByTime(450); });
      expect(screen.queryByRole('tooltip')).toBeNull();
      fireEvent.mouseLeave(short);
      const long = screen.getByRole('option', { name: LONG });
      fireEvent.mouseEnter(long);
      act(() => { vi.advanceTimersByTime(450); });
      expect(screen.getByRole('tooltip').textContent).toBe(LONG);
    });

    it('makes the list at least as wide as the control and at most the viewport', () => {
      Object.defineProperty(window, 'innerWidth', { value: 800, configurable: true });
      vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
        const width = this.getAttribute('role') === 'listbox' ? 784 : 240;
        return { top: 100, bottom: 128, left: 20, right: 20 + width, width, height: 28, x: 20, y: 100, toJSON() {} };
      });
      const { trigger } = setup({ value: 'long', options: longOpts });
      fireEvent.click(trigger);
      const list = screen.getByRole('listbox');
      expect(list.style.minWidth).toBe('240px');
      expect(list.style.maxWidth).toBe('784px');
    });
  });
});
