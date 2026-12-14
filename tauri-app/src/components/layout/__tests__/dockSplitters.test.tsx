import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { createRef } from 'react';
import { PanelResizer } from '../PanelResizer';
import { ZoneSplitter } from '../ZoneSplitter';

vi.mock('../../../services/appService', () => ({ appService: { persistLayout: vi.fn() } }));

afterEach(cleanup);

describe('PanelResizer', () => {
  it.each([
    ['left', 'vertical', 'Resize left dock', 'cursor-col-resize'],
    ['right', 'vertical', 'Resize right dock', 'cursor-col-resize'],
    ['bottom', 'horizontal', 'Resize bottom dock', 'cursor-row-resize'],
  ] as const)('the %s resizer is a named, focusable separator', (direction, orientation, name, cursor) => {
    render(<PanelResizer direction={direction} onResize={vi.fn()} />);
    const separator = screen.getByRole('separator', { name });
    expect(separator).toHaveAttribute('aria-orientation', orientation);
    expect(separator).toHaveAttribute('tabindex', '0');
    expect(separator).toHaveClass(cursor);
  });

  it.each([
    // The callback takes how much the dock grows, as for a mouse drag.
    ['left', 'ArrowRight', 16],
    ['left', 'ArrowLeft', -16],
    ['right', 'ArrowLeft', 16],
    ['right', 'ArrowRight', -16],
    ['bottom', 'ArrowUp', 16],
    ['bottom', 'ArrowDown', -16],
  ] as const)('%s resizer: %s resizes the dock by %d px', (direction, key, delta) => {
    const onResize = vi.fn();
    const outer = vi.fn();
    render(
      <div onKeyDown={outer}>
        <PanelResizer direction={direction} onResize={onResize} />
      </div>,
    );
    fireEvent.keyDown(screen.getByRole('separator'), { key });
    expect(onResize).toHaveBeenCalledWith(delta);
    // The arrow key does not reach app shortcuts such as nudging.
    expect(outer).not.toHaveBeenCalled();
  });

  it('ignores arrows across its orientation and leaves them to the app', () => {
    const onResize = vi.fn();
    render(<PanelResizer direction="right" onResize={onResize} />);
    fireEvent.keyDown(screen.getByRole('separator'), { key: 'ArrowUp' });
    expect(onResize).not.toHaveBeenCalled();
  });

  it('still resizes by mouse drag', () => {
    const onResize = vi.fn();
    render(<PanelResizer direction="right" onResize={onResize} />);
    fireEvent.mouseDown(screen.getByRole('separator'), { clientX: 500 });
    fireEvent.mouseMove(window, { clientX: 480 });
    fireEvent.mouseUp(window);
    expect(onResize).toHaveBeenCalledWith(20);
  });

  it('draws a hairline that thickens while dragging', () => {
    render(<PanelResizer direction="left" onResize={vi.fn()} />);
    const separator = screen.getByRole('separator');
    const line = separator.firstElementChild as HTMLElement;
    expect(line.className).toContain('w-px');
    fireEvent.mouseDown(separator, { clientX: 10 });
    expect(separator).toHaveAttribute('data-dragging', 'true');
    expect(line.className).toContain('w-[3px]');
    fireEvent.mouseUp(window);
    expect(separator).not.toHaveAttribute('data-dragging');
  });
});

describe('ZoneSplitter', () => {
  it('keeps its separator role, name and cursor, and thickens its hairline while dragging', () => {
    const containerRef = createRef<HTMLDivElement>();
    render(<div ref={containerRef}><ZoneSplitter containerRef={containerRef} onDragRatio={vi.fn()} testId="split" /></div>);
    const splitter = screen.getByTestId('split');
    expect(splitter).toHaveAttribute('role', 'separator');
    expect(splitter).toHaveAttribute('aria-orientation', 'horizontal');
    expect(splitter).toHaveAccessibleName('Panels');
    expect(splitter).toHaveClass('cursor-row-resize');
    const line = splitter.firstElementChild as HTMLElement;
    expect(line.className).toContain('h-px');
    fireEvent.mouseDown(splitter);
    expect(splitter).toHaveAttribute('data-dragging', 'true');
    expect(line.className).toContain('h-[3px]');
    fireEvent.mouseUp(document);
    expect(splitter).not.toHaveAttribute('data-dragging');
  });
});
