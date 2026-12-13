import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  JOG_CARDINALS,
  JOG_DIAGONALS,
  JOG_DIAL_RECTS,
  JOG_DIAL_SIZE,
  JogDial,
  type JogDialRect,
  type JogDirection,
} from '../JogDial';

const LABELS: Record<JogDirection, string> = {
  northwest: 'Jog Northwest',
  up: 'Jog Up',
  northeast: 'Jog Northeast',
  left: 'Jog Left',
  right: 'Jog Right',
  southwest: 'Jog Southwest',
  down: 'Jog Down',
  southeast: 'Jog Southeast',
};

function renderDial(disabled = false) {
  const handlers = {
    onPressStart: vi.fn(),
    onPressEnd: vi.fn(),
    onPressCancel: vi.fn(),
  };
  render(<JogDial disabled={disabled} labels={LABELS} {...handlers} />);
  return handlers;
}

function jogButton(name: string) {
  return screen.getByRole('button', { name }) as HTMLButtonElement;
}

function intersects(a: JogDialRect, b: JogDialRect) {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}

afterEach(cleanup);

describe('JogDial', () => {
  it('has eight buttons by accessible name', () => {
    renderDial();
    expect(screen.getAllByRole('button')).toHaveLength(8);
    for (const label of Object.values(LABELS)) {
      const button = jogButton(label);
      expect(button.type).toBe('button');
      expect(button.getAttribute('title')).toBeNull();
    }
  });

  it('passes pointer down then up through as press start then press end', () => {
    const handlers = renderDial();
    const up = jogButton('Jog Up');
    fireEvent.pointerDown(up, { pointerId: 1 });
    expect(handlers.onPressStart).toHaveBeenCalledTimes(1);
    expect(handlers.onPressStart.mock.calls[0][0]).toBe('up');
    expect(up.getAttribute('data-pressed')).toBe('true');
    expect(up.className).toContain('bg-bb-accent');
    expect(up.className).toContain('text-bb-on-accent');
    fireEvent.pointerUp(up, { pointerId: 1 });
    expect(handlers.onPressEnd).toHaveBeenCalledTimes(1);
    expect(handlers.onPressEnd.mock.calls[0][0]).toBe('up');
    expect(handlers.onPressCancel).not.toHaveBeenCalled();
    expect(up.getAttribute('data-pressed')).toBeNull();
  });

  it('passes pointer cancel and lost capture through as press cancel', () => {
    const handlers = renderDial();
    const sw = jogButton('Jog Southwest');
    fireEvent.pointerDown(sw, { pointerId: 1 });
    fireEvent.pointerCancel(sw, { pointerId: 1 });
    expect(handlers.onPressCancel).toHaveBeenCalledTimes(1);
    expect(handlers.onPressCancel.mock.calls[0][0]).toBe('southwest');
    expect(sw.getAttribute('data-pressed')).toBeNull();

    fireEvent.pointerDown(sw, { pointerId: 2 });
    fireEvent.lostPointerCapture(sw, { pointerId: 2 });
    expect(handlers.onPressCancel).toHaveBeenCalledTimes(2);
    expect(handlers.onPressEnd).not.toHaveBeenCalled();
  });

  it('disables all eight buttons', () => {
    renderDial(true);
    for (const label of Object.values(LABELS)) {
      expect(jogButton(label).disabled).toBe(true);
    }
  });

  it('positions each button from JOG_DIAL_RECTS', () => {
    renderDial();
    for (const [dir, rect] of Object.entries(JOG_DIAL_RECTS) as Array<[JogDirection, JogDialRect]>) {
      const style = jogButton(LABELS[dir]).style;
      expect([style.left, style.top, style.width, style.height]).toEqual([
        `${rect.x}px`,
        `${rect.y}px`,
        `${rect.w}px`,
        `${rect.h}px`,
      ]);
    }
  });

  it('keeps every pair of the eight targets apart, with no shared strip', () => {
    const entries = Object.entries(JOG_DIAL_RECTS) as Array<[JogDirection, JogDialRect]>;
    expect(entries).toHaveLength(8);
    for (let i = 0; i < entries.length; i += 1) {
      for (let j = i + 1; j < entries.length; j += 1) {
        const [a, ra] = entries[i]!;
        const [b, rb] = entries[j]!;
        expect(intersects(ra, rb), `${a}/${b}`).toBe(false);
      }
    }
  });

  it('keeps cardinal and diagonal targets apart, inside the box, and at least 24 x 24', () => {
    expect([...JOG_CARDINALS, ...JOG_DIAGONALS].sort()).toEqual(Object.keys(JOG_DIAL_RECTS).sort());
    for (const cardinal of JOG_CARDINALS) {
      for (const diagonal of JOG_DIAGONALS) {
        expect(intersects(JOG_DIAL_RECTS[cardinal], JOG_DIAL_RECTS[diagonal]), `${cardinal}/${diagonal}`).toBe(false);
      }
    }
    for (const [dir, rect] of Object.entries(JOG_DIAL_RECTS)) {
      expect(rect.w, dir).toBeGreaterThanOrEqual(24);
      expect(rect.h, dir).toBeGreaterThanOrEqual(24);
      expect(rect.x + rect.w, dir).toBeLessThanOrEqual(JOG_DIAL_SIZE);
      expect(rect.y + rect.h, dir).toBeLessThanOrEqual(JOG_DIAL_SIZE);
    }
  });
});
