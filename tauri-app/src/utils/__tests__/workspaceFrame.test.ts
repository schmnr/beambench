import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { waitForWorkspacePaint, workspaceFrame } from '../workspaceFrame';

describe('workspace painting', () => {
  let frame: FrameRequestCallback;
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
      frame = callback;
      return 1;
    });
    vi.stubGlobal('cancelAnimationFrame', vi.fn());
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('completes when a hidden webview never calls the frame callback', async () => {
    const paint = waitForWorkspacePaint();
    vi.advanceTimersByTime(200);
    await paint;
    expect(cancelAnimationFrame).toHaveBeenCalledTimes(2);
  });

  it('ignores a late frame if a window becomes visible after the timer', () => {
    const draw = vi.fn();
    workspaceFrame(draw);
    vi.advanceTimersByTime(100);
    frame(200);
    expect(draw).toHaveBeenCalledTimes(1);
  });

  it('cleans up both paths on completion or cancellation', () => {
    const draw = vi.fn();
    workspaceFrame(draw);
    frame(16);
    workspaceFrame(draw)();
    frame(32);
    expect(draw).toHaveBeenCalledExactlyOnceWith(16);
    expect(vi.getTimerCount()).toBe(0);
  });
});
