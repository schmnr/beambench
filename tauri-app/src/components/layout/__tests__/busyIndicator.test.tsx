import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import '../../../i18n';
import { BUSY_INDICATOR_DELAY_MS, BusyIndicator } from '../BusyIndicator';
import { fileDisplayName, useBusyStore, withBusy } from '../../../stores/busyStore';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe('BusyIndicator', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useBusyStore.setState({ activities: [] });
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('stays hidden for work that finishes quickly', async () => {
    render(<BusyIndicator />);
    const work = deferred<void>();
    let done!: Promise<void>;
    act(() => {
      done = withBusy('importing', 'coaster.svg', () => work.promise);
    });
    act(() => vi.advanceTimersByTime(BUSY_INDICATOR_DELAY_MS - 1));
    expect(screen.queryByTestId('busy-indicator')).toBeNull();
    await act(async () => {
      work.resolve();
      await done;
    });
    act(() => vi.advanceTimersByTime(1000));
    expect(screen.queryByTestId('busy-indicator')).toBeNull();
  });

  it('names the file once the work takes longer than a moment, then goes away', async () => {
    render(<BusyIndicator />);
    const work = deferred<void>();
    let done!: Promise<void>;
    act(() => {
      done = withBusy('opening', 'big.lzrproj', () => work.promise);
    });
    act(() => vi.advanceTimersByTime(BUSY_INDICATOR_DELAY_MS));
    expect(screen.getByRole('status')).toHaveTextContent('Opening big.lzrproj…');
    await act(async () => {
      work.resolve();
      await done;
    });
    expect(screen.queryByTestId('busy-indicator')).toBeNull();
  });

  it('goes away when the work fails, and passes the failure on', async () => {
    render(<BusyIndicator />);
    const work = deferred<void>();
    let done!: Promise<void>;
    act(() => {
      done = withBusy('saving', 'job.lzrproj', () => work.promise);
    });
    act(() => vi.advanceTimersByTime(BUSY_INDICATOR_DELAY_MS));
    expect(screen.getByRole('status')).toHaveTextContent('Saving job.lzrproj…');
    await act(async () => {
      work.reject(new Error('disk full'));
      await expect(done).rejects.toThrow('disk full');
    });
    expect(screen.queryByTestId('busy-indicator')).toBeNull();
    expect(useBusyStore.getState().activities).toEqual([]);
  });

  it('says "Importing files" for several files at once', () => {
    render(<BusyIndicator />);
    act(() => {
      void withBusy('importing', undefined, () => new Promise<void>(() => {}));
    });
    act(() => vi.advanceTimersByTime(BUSY_INDICATOR_DELAY_MS));
    expect(screen.getByRole('status')).toHaveTextContent('Importing files…');
  });

  it('shows only the file name of a path', () => {
    expect(fileDisplayName('/Users/me/Art/coaster.svg')).toBe('coaster.svg');
    expect(fileDisplayName('C:\\Art\\coaster.svg')).toBe('coaster.svg');
    expect(fileDisplayName('coaster.svg')).toBe('coaster.svg');
  });
});
