import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render } from '@testing-library/react';
import { ColorDot } from '../ColorDot';

afterEach(cleanup);

describe('ColorDot', () => {
  it('draws a round dot by default, unchanged', () => {
    const { container } = render(<ColorDot color="#ff0000" />);
    const dot = container.firstElementChild as HTMLElement;
    expect(dot).toHaveClass('rounded-full');
    expect(dot.style.width).toBe('10px');
    expect(dot.style.backgroundColor).toBe('rgb(255, 0, 0)');
  });

  it('draws the square layer mark: 3 px radius and a control-border ring', () => {
    const { container } = render(<ColorDot color="#00ff00" size={9} shape="square" />);
    const dot = container.firstElementChild as HTMLElement;
    expect(dot).toHaveClass('rounded-[3px]');
    expect(dot).not.toHaveClass('rounded-full');
    expect(dot.className).toContain('shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]');
    expect(dot.style.width).toBe('9px');
    expect(dot.style.height).toBe('9px');
  });

  it('draws the layer colour swatch: control radius and a control-border ring', () => {
    const { container } = render(<ColorDot color="#0000ff" size={28} shape="swatch" />);
    const dot = container.firstElementChild as HTMLElement;
    expect(dot).toHaveClass('rounded-bb-control');
    expect(dot.className).toContain('shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]');
    expect(dot.style.width).toBe('28px');
    expect(dot.style.backgroundColor).toBe('rgb(0, 0, 255)');
  });
});
