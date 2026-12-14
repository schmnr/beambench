import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { MovableResizableDialogFrame } from '../MovableResizableDialogFrame';

type FrameSnapshot = {
  left: number;
  top: number;
  width: number;
  height: number;
};

const reactStateMock = vi.hoisted(() => ({
  deferFrameUpdaters: false,
  pendingFrameUpdaters: [] as Array<(current: FrameSnapshot) => FrameSnapshot>,
}));

vi.mock('react', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react')>();
  return {
    ...actual,
    useState: <T,>(initialState: T | (() => T)) => {
      const [state, setState] = actual.useState(initialState);
      const isFrameState =
        typeof state === 'object' &&
        state !== null &&
        'left' in state &&
        'top' in state &&
        'width' in state &&
        'height' in state;
      if (!isFrameState) {
        return [state, setState];
      }

      const wrappedSetState: typeof setState = (nextState) => {
        if (reactStateMock.deferFrameUpdaters && typeof nextState === 'function') {
          reactStateMock.pendingFrameUpdaters.push(
            nextState as (current: FrameSnapshot) => FrameSnapshot,
          );
          return;
        }
        setState(nextState);
      };
      return [state, wrappedSetState];
    },
  };
});

afterEach(() => {
  cleanup();
  reactStateMock.deferFrameUpdaters = false;
  reactStateMock.pendingFrameUpdaters.length = 0;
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

function takePendingFrameUpdate(): (current: FrameSnapshot) => FrameSnapshot {
  expect(reactStateMock.pendingFrameUpdaters).toHaveLength(1);
  const [updater] = reactStateMock.pendingFrameUpdaters.splice(0, 1);
  return updater;
}

describe('MovableResizableDialogFrame', () => {
  it('uses a drag snapshot when the frame updater runs after mouseup clears refs', () => {
    renderFrame();
    const startFrame = readFrame();
    reactStateMock.deferFrameUpdaters = true;

    fireEvent.mouseDown(screen.getByTestId('test-dialog-drag-handle'), {
      clientX: 100,
      clientY: 100,
    });
    fireEvent.mouseMove(document, { clientX: 140, clientY: 130 });
    fireEvent.mouseUp(document);

    let nextFrame: FrameSnapshot | undefined;
    expect(() => {
      nextFrame = takePendingFrameUpdate()(startFrame);
    }).not.toThrow();
    expect(nextFrame).toBeDefined();
    expect(nextFrame!.left).toBe(startFrame.left + 40);
    expect(nextFrame!.top).toBe(startFrame.top + 30);
  });

  it('uses a resize snapshot when the frame updater runs after mouseup clears refs', () => {
    renderFrame();
    const startFrame = readFrame();
    reactStateMock.deferFrameUpdaters = true;

    fireEvent.mouseDown(screen.getByTestId('test-dialog-resize-handle'), {
      clientX: 300,
      clientY: 300,
    });
    fireEvent.mouseMove(document, { clientX: 360, clientY: 340 });
    fireEvent.mouseUp(document);

    let nextFrame: FrameSnapshot | undefined;
    expect(() => {
      nextFrame = takePendingFrameUpdate()(startFrame);
    }).not.toThrow();
    expect(nextFrame).toBeDefined();
    expect(nextFrame!.width).toBe(startFrame.width + 60);
    expect(nextFrame!.height).toBe(startFrame.height + 40);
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

    fireEvent.mouseDown(screen.getByTestId('test-dialog-resize-handle'), { button: 0, clientX: 0, clientY: 0 });
    fireEvent.mouseMove(window, { clientX: 0, clientY: 10 });
    fireEvent.mouseUp(window);
    expect(dialog.style.maxHeight).toBe('');
    expect(dialog.style.height).not.toBe('');
  });
});
