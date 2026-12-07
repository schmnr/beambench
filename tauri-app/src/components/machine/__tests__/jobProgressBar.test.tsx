import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup } from '@testing-library/react';
import { JobProgressBar } from '../JobProgressBar';
import { useMachineStore } from '../../../stores/machineStore';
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

  it('shows no pass line for other jobs', () => {
    useMachineStore.setState({ jobProgress: makeJobProgress({ state: 'running', total_lines: 10 }) });
    render(<JobProgressBar />);
    expect(screen.queryByText(/^Pass \d+ of \d+$/)).toBeNull();
  });

  it('renders nothing without job progress', () => {
    const { container } = render(<JobProgressBar />);
    expect(container.firstChild).toBeNull();
  });

  it('shows the finishing label and pulses the bar when running at >= 99.9%', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'running',
        total_lines: 1000,
        acknowledged_lines: 1000,
      }),
    });
    const { container } = render(<JobProgressBar />);

    expect(screen.getByText(FINISHING_KEY)).toBeTruthy();
    const bar = container.querySelector('.bg-bb-accent');
    expect(bar?.className).toContain('animate-pulse');
  });

  it('does not show the finishing label mid-job', () => {
    useMachineStore.setState({
      jobProgress: makeJobProgress({
        state: 'running',
        total_lines: 1000,
        acknowledged_lines: 500,
      }),
    });
    const { container } = render(<JobProgressBar />);

    expect(screen.queryByText(FINISHING_KEY)).toBeNull();
    const bar = container.querySelector('.bg-bb-accent');
    expect(bar?.className).not.toContain('animate-pulse');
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
