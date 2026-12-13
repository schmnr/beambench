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

describe('icon buttons', () => {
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
