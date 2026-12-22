import { describe, it, expect, vi } from 'vitest';
import { render, screen, fireEvent } from '@testing-library/react';
import { FloatingPanel } from '../FloatingPanel';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));

describe('FloatingPanel', () => {
  const defaultProps = {
    panelId: 'test_panel',
    title: 'Test Panel',
    x: 100,
    y: 200,
    width: 400,
    height: 300,
    zIndex: 1,
    onClose: vi.fn(),
    onDock: vi.fn(),
    onMove: vi.fn(),
    onResize: vi.fn(),
    onFocus: vi.fn(),
  };

  it('renders panel with title and content', () => {
    render(
      <FloatingPanel {...defaultProps}>
        <div data-testid="panel-content">Hello</div>
      </FloatingPanel>,
    );
    expect(screen.getByText('Test Panel')).toBeDefined();
    expect(screen.getByTestId('panel-content')).toBeDefined();
  });

  it('close button calls onClose', () => {
    const onClose = vi.fn();
    render(
      <FloatingPanel {...defaultProps} onClose={onClose}>
        <div>Content</div>
      </FloatingPanel>,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Close panel' }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('dock button calls onDock', () => {
    const onDock = vi.fn();
    render(
      <FloatingPanel {...defaultProps} onDock={onDock}>
        <div>Content</div>
      </FloatingPanel>,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Dock panel' }));
    expect(onDock).toHaveBeenCalledTimes(1);
  });

  it('applies correct z-index style', () => {
    render(
      <FloatingPanel {...defaultProps} zIndex={5}>
        <div>Content</div>
      </FloatingPanel>,
    );
    const panel = screen.getByTestId('floating-panel-test_panel');
    expect(panel.style.zIndex).toBe('35'); // 30 + 5
  });

  it('draws on the elevated surface with the title in the title type', () => {
    render(
      <FloatingPanel {...defaultProps}>
        <div>Content</div>
      </FloatingPanel>,
    );
    const panel = screen.getByTestId('floating-panel-test_panel');
    for (const cls of ['bg-bb-surface-elevated', 'shadow-bb-popover', 'rounded-bb-panel']) {
      expect(panel.className).toContain(cls);
    }
    expect(screen.getByText('Test Panel').className).toContain('text-title');
    for (const name of ['Close panel', 'Dock panel']) {
      expect(screen.getByRole('button', { name }).getAttribute('title')).toBeNull();
    }
  });

  it('mousedown on panel calls onFocus', () => {
    const onFocus = vi.fn();
    render(
      <FloatingPanel {...defaultProps} onFocus={onFocus}>
        <div data-testid="panel-content">Content</div>
      </FloatingPanel>,
    );
    fireEvent.mouseDown(screen.getByTestId('floating-panel-test_panel'));
    expect(onFocus).toHaveBeenCalled();
  });

  it('moves a floating panel to the release point without a mousemove', () => {
    const onMove = vi.fn();
    render(<FloatingPanel {...defaultProps} x={100} y={100} onMove={onMove}>Content</FloatingPanel>);
    const titleBar = screen.getByText('Test Panel').closest('[class*="cursor-move"]')!;
    fireEvent.mouseDown(titleBar, { clientX: 120, clientY: 110 });
    fireEvent.mouseUp(document, { clientX: 175, clientY: 140 });
    expect(onMove).toHaveBeenCalledExactlyOnceWith(155, 130);
  });

  it('cleans up document listeners on unmount during drag', () => {
    const removeSpy = vi.spyOn(document, 'removeEventListener');
    const { unmount } = render(
      <FloatingPanel {...defaultProps}>
        <div>Content</div>
      </FloatingPanel>,
    );
    // Find the title bar (cursor-move element) and initiate a drag
    const titleBar = screen.getByText('Test Panel').closest('[class*="cursor-move"]')!;
    fireEvent.mouseDown(titleBar, { clientX: 100, clientY: 200 });

    // Unmount mid-drag — cleanup effect should remove listeners
    unmount();

    const removeCalls = removeSpy.mock.calls.filter(
      ([type]) => type === 'mousemove' || type === 'mouseup',
    );
    expect(removeCalls.length).toBeGreaterThanOrEqual(2);
    removeSpy.mockRestore();
  });

  it('cleans up document listeners on unmount during resize', () => {
    const removeSpy = vi.spyOn(document, 'removeEventListener');
    const { unmount, container } = render(
      <FloatingPanel {...defaultProps}>
        <div>Content</div>
      </FloatingPanel>,
    );
    // Find the resize handle (cursor-nwse-resize element)
    const resizeHandle = container.querySelector('[class*="cursor-nwse-resize"]')
      ?? document.querySelector('[class*="cursor-nwse-resize"]');
    expect(resizeHandle).not.toBeNull();
    fireEvent.mouseDown(resizeHandle!, { clientX: 500, clientY: 500 });

    // Unmount mid-resize — cleanup effect should remove listeners
    unmount();

    const removeCalls = removeSpy.mock.calls.filter(
      ([type]) => type === 'mousemove' || type === 'mouseup',
    );
    expect(removeCalls.length).toBeGreaterThanOrEqual(2);
    removeSpy.mockRestore();
  });

  it('resizes only the width from the right edge and only the height from the bottom edge', () => {
    const onResize = vi.fn();
    const onMove = vi.fn();
    render(
      <FloatingPanel {...defaultProps} width={300} height={400} onResize={onResize} onMove={onMove}>
        <div>Content</div>
      </FloatingPanel>,
    );
    const drag = (edge: string) => {
      fireEvent.mouseDown(screen.getByTestId(`floating-panel-test_panel-resize-${edge}`), { clientX: 100, clientY: 100 });
      fireEvent.mouseMove(document, { clientX: 150, clientY: 180 });
      fireEvent.mouseUp(document, { clientX: 150, clientY: 180 });
    };
    drag('e');
    expect(onResize).toHaveBeenLastCalledWith(350, 400);
    drag('s');
    expect(onResize).toHaveBeenLastCalledWith(300, 480);
    expect(onMove).not.toHaveBeenCalled();
  });

  it('resizes from the top left corner while the bottom right stays put', () => {
    const onResize = vi.fn();
    const onMove = vi.fn();
    render(
      <FloatingPanel {...defaultProps} width={300} height={400} onResize={onResize} onMove={onMove}>
        <div>Content</div>
      </FloatingPanel>,
    );
    fireEvent.mouseDown(screen.getByTestId('floating-panel-test_panel-resize-nw'), { clientX: 100, clientY: 200 });
    fireEvent.mouseUp(document, { clientX: 70, clientY: 150 });
    // The panel starts at 100, 200.
    expect(onMove).toHaveBeenLastCalledWith(70, 150);
    expect(onResize).toHaveBeenLastCalledWith(330, 450);
  });

  it('widens to the left and grows down from the bottom left corner', () => {
    const onResize = vi.fn();
    const onMove = vi.fn();
    render(
      <FloatingPanel {...defaultProps} x={240} y={180} width={420} height={300} minWidth={250} onResize={onResize} onMove={onMove}>
        <div>Content</div>
      </FloatingPanel>,
    );
    fireEvent.mouseDown(screen.getByTestId('floating-panel-test_panel-resize-sw'), { clientX: 240, clientY: 480 });
    for (const [clientX, clientY] of [[200, 500], [170, 540], [140, 580]]) fireEvent.mouseMove(document, { clientX, clientY });
    fireEvent.mouseUp(document, { clientX: 140, clientY: 580 });
    expect(onMove).toHaveBeenLastCalledWith(140, 180);
    expect(onResize).toHaveBeenLastCalledWith(520, 400);
  });
});
