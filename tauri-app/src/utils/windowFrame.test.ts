import { describe, expect, it } from 'vitest';
import { resizeFrame } from './windowFrame';

describe('resizeFrame', () => {
  const min = { width: 200, height: 160 };

  it('keeps enough of a window hanging off the app in reach when it shrinks from the left or top', () => {
    const start = { left: window.innerWidth - 150, top: window.innerHeight - 60, width: 400, height: 300 };
    const next = resizeFrame(start, 'nw', 500, 500, min);
    expect(next.left).toBe(window.innerWidth - 100);
    expect(next.top).toBe(window.innerHeight - 40);
    // The opposite sides have not moved.
    expect(next.left + next.width).toBe(start.left + start.width);
    expect(next.top + next.height).toBe(start.top + start.height);
  });

  it('does not jump when the window already sits past that limit', () => {
    const start = { left: window.innerWidth - 80, top: 0, width: 400, height: 300 };
    expect(resizeFrame(start, 'w', 1, 0, min)).toEqual(start);
    expect(resizeFrame(start, 'w', -30, 0, min)).toMatchObject({ left: start.left - 30, width: 430 });
  });
});
