import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { Tooltip } from '../Tooltip';
import { IconButton } from '../IconButton';
import { IconToggleButton } from '../IconToggleButton';

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });

function setup(props: { label?: string; shortcut?: string | null } = {}) {
  const onMouseEnter = vi.fn();
  render(
    <Tooltip label={props.label ?? 'Save'} shortcut={props.shortcut}>
      <button onMouseEnter={onMouseEnter}>Target</button>
    </Tooltip>,
  );
  return { btn: screen.getByRole('button', { name: 'Target' }), onMouseEnter };
}

describe('Tooltip', () => {
  it('appears 400 ms after hover, not before', () => {
    const { btn, onMouseEnter } = setup();
    fireEvent.mouseEnter(btn);
    expect(onMouseEnter).toHaveBeenCalled();
    wait(399);
    expect(screen.queryByRole('tooltip')).toBeNull();
    wait(1);
    expect(screen.getByRole('tooltip').textContent).toContain('Save');
  });

  it('appears immediately on keyboard focus', () => {
    const { btn } = setup();
    fireEvent.focus(btn);
    expect(screen.getByRole('tooltip')).toBeTruthy();
  });

  it.each([
    ['pointer leave', (b: HTMLElement) => fireEvent.mouseLeave(b)],
    ['blur', (b: HTMLElement) => fireEvent.blur(b)],
    ['Escape', (b: HTMLElement) => fireEvent.keyDown(b, { key: 'Escape' })],
    ['pointer down', (b: HTMLElement) => fireEvent.pointerDown(b)],
  ])('hides on %s', (_name, act2) => {
    const { btn } = setup();
    fireEvent.focus(btn);
    expect(screen.getByRole('tooltip')).toBeTruthy();
    act2(btn);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  function setupInDialog() {
    const onDialogKey = vi.fn();
    render(
      <div role="dialog" onKeyDown={onDialogKey}>
        <Tooltip label="Save">
          <button>Target</button>
        </Tooltip>
      </div>,
    );
    return { btn: screen.getByRole('button', { name: 'Target' }), onDialogKey };
  }

  it('keeps the Escape that hides a visible tooltip from closing the enclosing dialog', () => {
    const onWindowKey = vi.fn();
    window.addEventListener('keydown', onWindowKey);
    try {
      const { btn, onDialogKey } = setupInDialog();
      fireEvent.focus(btn);
      expect(screen.getByRole('tooltip')).toBeTruthy();
      fireEvent.keyDown(btn, { key: 'Escape' });
      expect(screen.queryByRole('tooltip')).toBeNull();
      expect(onDialogKey).not.toHaveBeenCalled();
      expect(onWindowKey).not.toHaveBeenCalled();
    } finally {
      window.removeEventListener('keydown', onWindowKey);
    }
  });

  it('lets Escape through untouched when no tooltip is visible', () => {
    const { btn, onDialogKey } = setupInDialog();
    fireEvent.keyDown(btn, { key: 'Escape' });
    expect(onDialogKey).toHaveBeenCalledTimes(1);
    // A pending (not yet shown) tooltip does not swallow it either.
    fireEvent.mouseEnter(btn);
    wait(200);
    fireEvent.keyDown(btn, { key: 'Escape' });
    expect(onDialogKey).toHaveBeenCalledTimes(2);
    wait(500);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('hides a visible tooltip when anything scrolls', () => {
    const other = document.createElement('div');
    document.body.appendChild(other);
    try {
      const { btn } = setup();
      fireEvent.focus(btn);
      expect(screen.getByRole('tooltip')).toBeTruthy();
      fireEvent.scroll(other);
      expect(screen.queryByRole('tooltip')).toBeNull();
      fireEvent.blur(btn);
      fireEvent.focus(btn);
      expect(screen.getByRole('tooltip')).toBeTruthy();
      fireEvent.scroll(document);
      expect(screen.queryByRole('tooltip')).toBeNull();
    } finally {
      other.remove();
    }
  });

  it('cancels a pending show when the pointer leaves', () => {
    const { btn } = setup();
    fireEvent.mouseEnter(btn);
    wait(200);
    fireEvent.mouseLeave(btn);
    wait(500);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('shows the shortcut in a separate element and describes the child by it', () => {
    const { btn } = setup({ shortcut: 'Ctrl+S' });
    fireEvent.focus(btn);
    const tip = screen.getByRole('tooltip');
    const key = tip.querySelector('kbd');
    expect(key?.textContent).toBe('Ctrl+S');
    expect(btn.getAttribute('aria-describedby')).toBe(tip.id);
  });

  it('keeps the child own aria-describedby', () => {
    render(
      <Tooltip label="Save"><button aria-describedby="other">T</button></Tooltip>,
    );
    const btn = screen.getByRole('button');
    expect(btn.getAttribute('aria-describedby')).toBe('other');
    fireEvent.focus(btn);
    expect(btn.getAttribute('aria-describedby')?.split(' ')).toContain('other');
    expect(btn.getAttribute('aria-describedby')?.split(' ')).toContain(screen.getByRole('tooltip').id);
  });

  it('renders nothing when the label is empty', () => {
    const { btn } = setup({ label: '' });
    fireEvent.focus(btn);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });
});

describe('disabled and pointer focus', () => {
  it('hides an open tooltip when the child becomes disabled', () => {
    const { rerender } = render(<Tooltip label="Save"><button>T</button></Tooltip>);
    fireEvent.focus(screen.getByRole('button'));
    expect(screen.getByRole('tooltip')).toBeTruthy();
    rerender(<Tooltip label="Save"><button disabled>T</button></Tooltip>);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('cancels a pending show when the child becomes disabled', () => {
    const { rerender } = render(<Tooltip label="Save"><button>T</button></Tooltip>);
    fireEvent.mouseEnter(screen.getByRole('button'));
    rerender(<Tooltip label="Save"><button disabled>T</button></Tooltip>);
    wait(500);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('never shows for a disabled child', () => {
    render(<Tooltip label="Save"><button disabled>T</button></Tooltip>);
    const btn = screen.getByRole('button');
    fireEvent.mouseEnter(btn);
    fireEvent.focus(btn);
    wait(500);
    expect(screen.queryByRole('tooltip')).toBeNull();
  });

  it('does not show for the focus caused by a pointer press', () => {
    const { btn } = setup();
    fireEvent.pointerDown(btn);
    fireEvent.focus(btn);
    expect(screen.queryByRole('tooltip')).toBeNull();
    fireEvent.blur(btn);
    fireEvent.focus(btn);
    expect(screen.getByRole('tooltip')).toBeTruthy();
  });

  it('treats a focus long after an unfocused press as keyboard focus', () => {
    const { btn } = setup();
    fireEvent.pointerDown(btn);
    wait(600);
    fireEvent.focus(btn);
    expect(screen.getByRole('tooltip')).toBeTruthy();
  });
});

describe('icon buttons', () => {
  it('IconButton falls back to a native title only while disabled', () => {
    const { rerender } = render(<IconButton icon={<span />} label="Camera" onClick={() => {}} disabled />);
    expect(screen.getByRole('button', { name: 'Camera' }).getAttribute('title')).toBe('Camera');
    rerender(<IconButton icon={<span />} label="Camera" onClick={() => {}} />);
    expect(screen.getByRole('button', { name: 'Camera' }).hasAttribute('title')).toBe(false);
  });

  it('IconButton has no title attribute and still has its aria-label', () => {
    render(<IconButton icon={<span />} label="Zoom in" onClick={() => {}} />);
    const btn = screen.getByRole('button', { name: 'Zoom in' });
    expect(btn.hasAttribute('title')).toBe(false);
  });

  it('IconToggleButton has no title attribute and still has its aria-label', () => {
    render(<IconToggleButton active label="Visible" icon={<span />} onClick={() => {}} />);
    expect(screen.getByRole('button', { name: 'Visible' }).hasAttribute('title')).toBe(false);
  });

  it('IconButton with a commandId shows the effective shortcut', () => {
    render(<IconButton icon={<span />} label="Save" commandId="file.save" onClick={() => {}} />);
    fireEvent.focus(screen.getByRole('button', { name: 'Save' }));
    expect(screen.getByRole('tooltip').querySelector('kbd')).not.toBeNull();
  });
});
