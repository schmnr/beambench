import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { MovableResizableDialogFrame } from '../MovableResizableDialogFrame';

type FrameSnapshot = {
  left: number;
  top: number;
  width: number;
  height: number;
};

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

function renderFrame(onRequestClose?: () => void) {
  render(
    <MovableResizableDialogFrame
      title="Test dialog"
      titleId="test-dialog-title"
      testId="test-dialog"
      initialWidth={320}
      initialHeight={240}
      minWidth={160}
      minHeight={120}
      onRequestClose={onRequestClose}
      footer={<button type="button">Done</button>}
    >
      <div>Dialog body</div>
    </MovableResizableDialogFrame>,
  );
}

function readFrame(): FrameSnapshot {
  const dialog = screen.getByTestId('test-dialog');
  return {
    left: parseFloat(dialog.style.left),
    top: parseFloat(dialog.style.top),
    width: parseFloat(dialog.style.width),
    height: parseFloat(dialog.style.height),
  };
}

describe('MovableResizableDialogFrame', () => {
  it('moves with its title bar', () => {
    renderFrame();
    const start = readFrame();
    fireEvent.mouseDown(screen.getByTestId('test-dialog-drag-handle'), { clientX: 100, clientY: 100 });
    fireEvent.mouseUp(document, { clientX: 140, clientY: 130 });
    fireEvent.mouseMove(document, { clientX: 400, clientY: 400 });
    expect(readFrame()).toEqual({ ...start, left: start.left + 40, top: start.top + 30 });
  });

  it('consumes Escape so it does not reach the canvas behind the dialog', () => {
    const onRequestClose = vi.fn();
    const backgroundKeyDown = vi.fn();
    window.addEventListener('keydown', backgroundKeyDown);
    renderFrame(onRequestClose);

    fireEvent.keyDown(screen.getByTestId('test-dialog-backdrop'), { key: 'Escape' });

    expect(onRequestClose).toHaveBeenCalledTimes(1);
    expect(backgroundKeyDown).not.toHaveBeenCalled();
    window.removeEventListener('keydown', backgroundKeyDown);
  });

  it('with closeOnEscape off, Escape stays in the dialog without closing it; the backdrop still closes', () => {
    const onRequestClose = vi.fn();
    const backgroundKeyDown = vi.fn();
    window.addEventListener('keydown', backgroundKeyDown);
    render(
      <MovableResizableDialogFrame
        title="Test dialog"
        titleId="test-dialog-title"
        testId="test-dialog"
        initialWidth={320}
        initialHeight={240}
        minWidth={160}
        minHeight={120}
        onRequestClose={onRequestClose}
        closeOnBackdropClick
        closeOnEscape={false}
        footer={<button type="button">Done</button>}
      >
        <div>Dialog body</div>
      </MovableResizableDialogFrame>,
    );

    fireEvent.keyDown(screen.getByTestId('test-dialog-backdrop'), { key: 'Escape' });
    expect(backgroundKeyDown).not.toHaveBeenCalled();
    document.body.focus();
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(onRequestClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId('test-dialog-backdrop'));
    expect(onRequestClose).toHaveBeenCalledTimes(1);
    window.removeEventListener('keydown', backgroundKeyDown);
  });

  it('still owns Escape when focus falls back to the document body', () => {
    const onRequestClose = vi.fn();
    const backgroundKeyDown = vi.fn();
    window.addEventListener('keydown', backgroundKeyDown);
    renderFrame(onRequestClose);

    document.body.focus();
    fireEvent.keyDown(document.body, { key: 'Escape' });

    expect(onRequestClose).toHaveBeenCalledTimes(1);
    expect(backgroundKeyDown).not.toHaveBeenCalled();
    window.removeEventListener('keydown', backgroundKeyDown);
  });

  it('keeps plain keys pressed inside the dialog away from canvas shortcuts, modifier chords pass', () => {
    const onRequestClose = vi.fn();
    const backgroundKeyDown = vi.fn();
    window.addEventListener('keydown', backgroundKeyDown);
    try {
      renderFrame(onRequestClose);
      const done = screen.getByRole('button', { name: 'Done' });
      for (const key of ['Delete', 'Backspace', 'ArrowLeft', 'ArrowRight', 'ArrowUp', 'PageDown', 'Enter', 'a', 'Tab']) {
        fireEvent.keyDown(done, { key });
      }
      fireEvent.keyDown(screen.getByTestId('test-dialog-backdrop'), { key: 'Delete' });
      fireEvent.keyDown(screen.getByText('Dialog body'), { key: 'ArrowLeft', shiftKey: true });
      expect(backgroundKeyDown).not.toHaveBeenCalled();
      expect(onRequestClose).not.toHaveBeenCalled();
      fireEvent.keyDown(done, { key: 's', ctrlKey: true });
      fireEvent.keyDown(done, { key: 'z', metaKey: true });
      fireEvent.keyDown(done, { key: 'F4', altKey: true });
      expect(backgroundKeyDown).toHaveBeenCalledTimes(3);
    } finally {
      window.removeEventListener('keydown', backgroundKeyDown);
    }
  });

  it('lets a plain Space through for the dialogs that use it window-wide (trace panning, preview playback)', () => {
    const backgroundKeyDown = vi.fn();
    window.addEventListener('keydown', backgroundKeyDown);
    try {
      renderFrame(vi.fn());
      fireEvent.keyDown(screen.getByText('Dialog body'), { key: ' ', code: 'Space' });
      expect(backgroundKeyDown).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', backgroundKeyDown);
    }
  });

  it('lets a plain F1 through so Quick Help still opens from inside a dialog; a plain letter stays in', () => {
    const backgroundKeyDown = vi.fn();
    window.addEventListener('keydown', backgroundKeyDown);
    try {
      renderFrame(vi.fn());
      const done = screen.getByRole('button', { name: 'Done' });
      fireEvent.keyDown(done, { key: 'F1' });
      expect(backgroundKeyDown).toHaveBeenCalledTimes(1);
      expect(backgroundKeyDown.mock.calls[0][0].key).toBe('F1');
      fireEvent.keyDown(done, { key: 'h' });
      expect(backgroundKeyDown).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', backgroundKeyDown);
    }
  });

  it('names the backdrop with backdropTestId when given, and with "<testId>-backdrop" otherwise', () => {
    renderFrame();
    expect(screen.getByTestId('test-dialog-backdrop')).toHaveAttribute('data-bb-dialog-frame');
    cleanup();
    render(
      <MovableResizableDialogFrame
        title="Other"
        titleId="other-title"
        testId="other-dialog"
        backdropTestId="other-overlay"
        initialWidth={320}
        initialHeight={240}
        minWidth={160}
        minHeight={120}
        footer={null}
      >
        <div>Body</div>
      </MovableResizableDialogFrame>,
    );
    expect(screen.getByTestId('other-overlay')).toHaveAttribute('data-bb-dialog-frame');
    expect(screen.queryByTestId('other-dialog-backdrop')).toBeNull();
    expect(screen.getByTestId('other-dialog')).toHaveAttribute('role', 'dialog');
  });

  it('keeps wheel events from reaching the workspace behind the dialog', () => {
    const backgroundWheel = vi.fn();
    window.addEventListener('wheel', backgroundWheel);
    renderFrame();

    fireEvent.wheel(screen.getByText('Dialog body'), { deltaY: 120 });

    expect(backgroundWheel).not.toHaveBeenCalled();
    window.removeEventListener('wheel', backgroundWheel);
  });

  it('draws the footer bar for a footer, even an empty one, and none when the footer is left out', () => {
    const frame = (footer?: React.ReactNode) => (
      <MovableResizableDialogFrame title="F" titleId="f-title" testId="f-dialog"
        initialWidth={320} initialHeight={240} minWidth={160} minHeight={120}
        {...(footer === undefined ? {} : { footer })}>
        <div>Body</div>
      </MovableResizableDialogFrame>
    );
    const bars = () => screen.getByTestId('f-dialog').querySelectorAll(':scope > .border-t').length;
    render(frame(<button type="button">Done</button>));
    expect(bars()).toBe(1);
    cleanup();
    render(frame(null));
    expect(bars()).toBe(1);
    cleanup();
    render(frame());
    expect(bars()).toBe(0);
    expect(screen.getByText('Body')).toBeInTheDocument();
  });

  describe('initial focus', () => {
    const frame = (initialFocus?: (dialog: HTMLElement) => HTMLElement | null | undefined) => (
      <MovableResizableDialogFrame title="F" titleId="f-title" testId="f-dialog"
        initialWidth={320} initialHeight={240} minWidth={160} minHeight={120}
        {...(initialFocus ? { initialFocus } : {})}
        footer={<button type="button">Done</button>}>
        <button type="button">First</button>
      </MovableResizableDialogFrame>
    );

    it('focuses the backdrop on open by default', () => {
      render(frame());
      expect(document.activeElement).toBe(screen.getByTestId('f-dialog-backdrop'));
    });

    it('focuses the element initialFocus returns, given the dialog', () => {
      const pick = vi.fn((dialog: HTMLElement) => within(dialog).getByRole('button', { name: 'Done' }));
      render(frame(pick));
      expect(pick).toHaveBeenCalledWith(screen.getByTestId('f-dialog'));
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Done' }));
    });

    it('falls back to the backdrop when initialFocus finds nothing', () => {
      render(frame(() => null));
      expect(document.activeElement).toBe(screen.getByTestId('f-dialog-backdrop'));
    });
  });

  it('fits its content up to the initial height until the user resizes it', () => {
    render(
      <MovableResizableDialogFrame
        title="Test dialog"
        titleId="test-dialog-title"
        testId="test-dialog"
        initialWidth={320}
        initialHeight={240}
        fitContent
        minWidth={160}
        minHeight={120}
      >
        <div>Dialog body</div>
      </MovableResizableDialogFrame>,
    );
    const dialog = screen.getByTestId('test-dialog');
    expect(dialog.style.height).toBe('');
    expect(dialog.style.maxHeight).toBe('240px');

    // The content is 60 px tall, less than the smallest size.
    Object.defineProperty(dialog, 'offsetHeight', { configurable: true, value: 60 });
    const top = dialog.style.top;
    const edge = screen.getByTestId('test-dialog-resize-n');

    // A press without a drag is not a resize.
    fireEvent.mouseDown(edge, { clientX: 0, clientY: 0 });
    fireEvent.mouseMove(document, { clientX: 0, clientY: 0 });
    fireEvent.mouseUp(document, { clientX: 0, clientY: 0 });
    expect(dialog.style.maxHeight).toBe('240px');
    expect(window.localStorage.getItem('beambench.windowFrames')).toBeNull();

    fireEvent.mouseDown(edge, { clientX: 0, clientY: 0 });
    fireEvent.mouseMove(document, { clientX: 0, clientY: 1 });
    expect(dialog.style.maxHeight).toBe('');
    expect(dialog.style.height).toBe('120px');
    expect(dialog.style.top).toBe(top);
    fireEvent.mouseMove(document, { clientX: 0, clientY: -10 });
    fireEvent.mouseUp(document, { clientX: 0, clientY: -10 });
    expect(dialog.style.height).toBe('130px');
  });

  it('remembers the size of a first resize that ends before React catches up', () => {
    renderFrame();
    const edge = screen.getByTestId('test-dialog-resize-e');
    // One act, so no effect runs between the three events.
    act(() => {
      edge.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, clientX: 0, clientY: 0 }));
      document.dispatchEvent(new MouseEvent('mousemove', { clientX: 15, clientY: 0 }));
      document.dispatchEvent(new MouseEvent('mouseup', { clientX: 40, clientY: 0 }));
    });
    const saved = JSON.parse(window.localStorage.getItem('beambench.windowFrames') ?? '{}');
    expect(saved['test-dialog']).toMatchObject({ width: 360, height: 240 });
  });

  describe('resizing from any side', () => {
    it.each([
      ['n', { left: 0, top: -30, width: 0, height: 30 }],
      ['s', { left: 0, top: 0, width: 0, height: -30 }],
      ['e', { left: 0, top: 0, width: -40, height: 0 }],
      ['w', { left: -40, top: 0, width: 40, height: 0 }],
      ['nw', { left: -40, top: -30, width: 40, height: 30 }],
      ['ne', { left: 0, top: -30, width: -40, height: 30 }],
      ['sw', { left: -40, top: 0, width: 40, height: -30 }],
      ['se', { left: 0, top: 0, width: -40, height: -30 }],
    ])('dragging %s up and left moves only that side', (edge, change) => {
      renderFrame();
      const start = readFrame();
      fireEvent.mouseDown(screen.getByTestId(`test-dialog-resize-${edge}`), { clientX: 300, clientY: 300 });
      fireEvent.mouseMove(document, { clientX: 260, clientY: 270 });
      fireEvent.mouseUp(document, { clientX: 260, clientY: 270 });
      expect(readFrame()).toEqual({
        left: start.left + change.left,
        top: start.top + change.top,
        width: start.width + change.width,
        height: start.height + change.height,
      });
    });

    it('holds the opposite side still when the top left corner hits the smallest size', () => {
      renderFrame();
      const start = readFrame();
      fireEvent.mouseDown(screen.getByTestId('test-dialog-resize-nw'), { clientX: 0, clientY: 0 });
      fireEvent.mouseMove(document, { clientX: 900, clientY: 900 });
      fireEvent.mouseUp(document, { clientX: 900, clientY: 900 });
      expect(readFrame()).toEqual({
        left: start.left + start.width - 160,
        top: start.top + start.height - 120,
        width: 160,
        height: 120,
      });
    });

    it('does not close when a resize ends over the area behind the dialog', () => {
      const onRequestClose = vi.fn();
      render(
        <MovableResizableDialogFrame title="Test dialog" titleId="t" testId="test-dialog" initialWidth={320}
          initialHeight={240} minWidth={160} minHeight={120} onRequestClose={onRequestClose} closeOnBackdropClick>
          <div>Dialog body</div>
        </MovableResizableDialogFrame>,
      );
      const backdrop = screen.getByTestId('test-dialog-backdrop');
      fireEvent.mouseDown(screen.getByTestId('test-dialog-resize-e'), { clientX: 0, clientY: 0 });
      fireEvent.mouseUp(backdrop);
      // Browsers send the click to the nearest shared parent, the backdrop.
      fireEvent.click(backdrop);
      expect(onRequestClose).not.toHaveBeenCalled();

      fireEvent.mouseDown(backdrop);
      fireEvent.click(backdrop);
      expect(onRequestClose).toHaveBeenCalledOnce();
    });
  });

  describe('close button', () => {
    it('sits in the title bar and closes the dialog', () => {
      const onRequestClose = vi.fn();
      renderFrame(onRequestClose);
      const titleBar = within(screen.getByTestId('test-dialog-drag-handle'));
      fireEvent.click(titleBar.getByRole('button', { name: 'Close' }));
      expect(onRequestClose).toHaveBeenCalledOnce();
    });

    it('is greyed out while the dialog cannot close', () => {
      renderFrame();
      expect(screen.getByRole('button', { name: 'Close' })).toBeDisabled();
    });
  });

  describe('remembered size and position', () => {
    function moveAndResize() {
      fireEvent.mouseDown(screen.getByTestId('test-dialog-drag-handle'), { clientX: 100, clientY: 100 });
      fireEvent.mouseMove(document, { clientX: 130, clientY: 120 });
      fireEvent.mouseUp(document, { clientX: 130, clientY: 120 });
      fireEvent.mouseDown(screen.getByTestId('test-dialog-resize-se'), { clientX: 300, clientY: 300 });
      fireEvent.mouseMove(document, { clientX: 350, clientY: 340 });
      fireEvent.mouseUp(document, { clientX: 350, clientY: 340 });
    }

    it('opens again where and how large it was left', () => {
      renderFrame();
      moveAndResize();
      const left = readFrame();
      cleanup();
      renderFrame();
      expect(readFrame()).toEqual(left);
    });

    it('opens in full view when the app window is now smaller', () => {
      window.localStorage.setItem('beambench.windowFrames', JSON.stringify({
        'test-dialog': { left: 5000, top: 5000, width: 500, height: 400 },
      }));
      renderFrame();
      expect(readFrame()).toEqual({
        left: window.innerWidth - 500, top: window.innerHeight - 400, width: 500, height: 400,
      });
      cleanup();
      window.localStorage.setItem('beambench.windowFrames', JSON.stringify({
        'test-dialog': { left: 50, top: 50, width: 9000, height: 9000 },
      }));
      renderFrame();
      expect(readFrame()).toEqual({ left: 0, top: 0, width: window.innerWidth, height: window.innerHeight });
    });

    it('ignores a saved size that is not a size', () => {
      window.localStorage.setItem('beambench.windowFrames', JSON.stringify({
        'test-dialog': { left: 10, top: 10, width: 0, height: -10 },
      }));
      renderFrame();
      expect(readFrame()).toEqual({ left: 10, top: 10, width: 320, height: 240 });
    });

    it.each(['not json', '[]', '{"test-dialog":{"left":"x"}}', 'null'])('ignores damaged saved data: %s', (saved) => {
      renderFrame();
      const centered = readFrame();
      cleanup();
      window.localStorage.setItem('beambench.windowFrames', saved);
      renderFrame();
      expect(readFrame()).toEqual(centered);
    });

    it('always opens centered when told not to remember', () => {
      const frame = (
        <MovableResizableDialogFrame title="Question" titleId="t" testId="test-dialog" initialWidth={320}
          initialHeight={240} minWidth={160} minHeight={120} rememberFrame={false}>
          <div>Dialog body</div>
        </MovableResizableDialogFrame>
      );
      render(frame);
      const centered = readFrame();
      moveAndResize();
      expect(readFrame()).not.toEqual(centered);
      cleanup();
      render(frame);
      expect(readFrame()).toEqual(centered);
    });

    it('keeps fitting its content after being moved but not resized', () => {
      const frame = (
        <MovableResizableDialogFrame title="Wizard" titleId="t" testId="test-dialog" initialWidth={320}
          initialHeight={240} minWidth={160} minHeight={120} fitContent>
          <div>Dialog body</div>
        </MovableResizableDialogFrame>
      );
      render(frame);
      fireEvent.mouseDown(screen.getByTestId('test-dialog-drag-handle'), { clientX: 100, clientY: 100 });
      fireEvent.mouseMove(document, { clientX: 130, clientY: 120 });
      fireEvent.mouseUp(document, { clientX: 130, clientY: 120 });
      const left = screen.getByTestId('test-dialog').style.left;
      cleanup();
      render(frame);
      const dialog = screen.getByTestId('test-dialog');
      expect(dialog.style.left).toBe(left);
      expect(dialog.style.height).toBe('');
      expect(dialog.style.maxHeight).toBe('240px');
    });
  });
});
