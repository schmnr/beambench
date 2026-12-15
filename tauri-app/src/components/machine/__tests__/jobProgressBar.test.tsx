import { describe, it, expect, vi, afterEach } from 'vitest';
import { act, render, screen, cleanup } from '@testing-library/react';
import { JobProgressBar } from '../JobProgressBar';
import { useMachineStore } from '../../../stores/machineStore';
import { STATE_TONE_DOT_CLASS } from '../stateColors';
import { makeJobProgress } from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

afterEach(() => {
  cleanup();
  useMachineStore.setState({ jobProgress: null });
});

// New i18n key is not in the locale files yet; i18next returns the raw key.
const FINISHING_KEY = /Finishing, waiting for the machine/;

describe('JobProgressBar', () => {
  it('explains physical start after a file upload', () => {
    useMachineStore.setState({ jobProgress: makeJobProgress({ state: 'ready_to_run' }) });
    render(<JobProgressBar />);
    expect(screen.getByText(/Press the machine's physical button to start or resume/)).toBeTruthy();
  });

  it('shows Pass 37 of 300 while a sliced job runs', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'running',
        total_lines: 1000,
        acknowledged_lines: 120,
        depth_pass: { pass: 37, total: 300 },
      }),
    });
    render(<JobProgressBar />);
    expect(screen.getByText('Pass 37 of 300')).toBeTruthy();
  });

  it('shows the round in front while Global passes repeats a sliced layer', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'running',
        total_lines: 1000,
        acknowledged_lines: 120,
        depth_pass: { pass: 37, total: 300, round: { round: 2, of: 3 } },
      }),
    });
    render(<JobProgressBar />);
    expect(screen.getByText('Round 2 of 3, pass 37 of 300')).toBeTruthy();
  });

  it('shows no pass line for other jobs', () => {
    useMachineStore.setState({ jobProgress: makeJobProgress({ state: 'running', total_lines: 10 }) });
    render(<JobProgressBar />);
    expect(screen.queryByText(/^Pass \d+ of \d+$/)).toBeNull();
  });

  it('renders nothing without job progress', () => {
    const { container } = render(<JobProgressBar />);
    expect(container.firstChild).toBeNull();
  });

  it('shows the finishing label at >= 99.9% without pulsing the fill (the top bar signals running)', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'running',
        total_lines: 1000,
        acknowledged_lines: 1000,
      }),
    });
    render(<JobProgressBar />);

    expect(screen.getByText(FINISHING_KEY)).toBeTruthy();
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('100');
    expect(screen.getByTestId('job-progress-fill').className).not.toContain('animate-pulse');
  });

  it('shows a large percentage, the times, and a progressbar at the acknowledged share', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'running',
        total_lines: 1000,
        acknowledged_lines: 385,
        elapsed_secs: 72,
        estimated_remaining_secs: 125,
      }),
    });
    render(<JobProgressBar />);

    const bar = screen.getByRole('progressbar');
    expect(bar.getAttribute('aria-valuenow')).toBe('38');
    expect(bar.getAttribute('aria-valuemin')).toBe('0');
    expect(bar.getAttribute('aria-valuemax')).toBe('100');
    expect(screen.getByText('38%').className).toContain('text-readout');
    expect(screen.getByText('Elapsed: 1:12')).toBeTruthy();
    expect(screen.getByText('Remaining: ~2:05')).toBeTruthy();
    expect(screen.getByText('Running')).toBeTruthy();
    expect(screen.getByTestId('job-progress-fill').style.width).toBe('38.5%');
  });

  it('fills teal while running and amber while paused', () => {
    useMachineStore.setState({ jobProgress: makeJobProgress({ state: 'running', total_lines: 10, acknowledged_lines: 5 }) });
    const { rerender } = render(<JobProgressBar />);
    expect(screen.getByTestId('job-progress-fill').className).toContain(STATE_TONE_DOT_CLASS.running);
    act(() => useMachineStore.setState({ jobProgress: makeJobProgress({ state: 'paused', total_lines: 10, acknowledged_lines: 5 }) }));
    rerender(<JobProgressBar />);
    expect(screen.getByTestId('job-progress-fill').className).toContain(STATE_TONE_DOT_CLASS.paused);
    expect(screen.getByTestId('job-progress-fill').className).not.toContain(STATE_TONE_DOT_CLASS.running);
  });

  it('does not show the finishing label mid-job', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'running',
        total_lines: 1000,
        acknowledged_lines: 500,
      }),
    });
    render(<JobProgressBar />);

    expect(screen.queryByText(FINISHING_KEY)).toBeNull();
    expect(screen.getByTestId('job-progress-fill').className).not.toContain('animate-pulse');
  });

  it('does not show the finishing label when a non-running job sits at 100%', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'completed',
        total_lines: 1000,
        acknowledged_lines: 1000,
      }),
    });
    render(<JobProgressBar />);

    expect(screen.queryByText(FINISHING_KEY)).toBeNull();
  });

  it('shows the failure reason for failed jobs', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'failed',
        error_message: 'Controller reported Idle while bytes were still waiting for acknowledgement.',
      }),
    });
    render(<JobProgressBar />);

    expect(
      screen.getByText('Controller reported Idle while bytes were still waiting for acknowledgement.'),
    ).toBeTruthy();
  });
});
