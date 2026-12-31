import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ConnectionDiagnosticsPanel } from '../ConnectionDiagnosticsPanel';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { useMachineStore } from '../../../stores/machineStore';
import { feedbackService } from '../../../services/feedbackService';
import type { ConnectionDiagnosticsSnapshot } from '../../../types/feedback';

vi.mock('../../../services/feedbackService', () => ({
  feedbackService: {
    getConnectionDiagnostics: vi.fn(),
    saveReport: vi.fn(),
    previewReport: vi.fn(),
    submitReport: vi.fn(),
    revealReport: vi.fn(),
    startProtocolCapture: vi.fn(),
    stopProtocolCapture: vi.fn(),
    getProtocolCaptureStatus: vi.fn(),
  },
}));

const snapshot: ConnectionDiagnosticsSnapshot = {
  captured_at: '2026-05-15T12:00:00Z',
  ports_detected: [{
    name: '/dev/cu.usbserial-test',
    vendor_id: '0x10c4',
    product_id: '0xea60',
    in_use_by_beambench: false,
    available: true,
  }],
  machine: {
    connected: false,
    model: null,
    firmware_version: null,
    baud_rate: null,
    port_name: null,
    port_vendor_id: null,
    port_product_id: null,
    session_state: 'disconnected',
    handshake_message: 'No GRBL response.',
  },
  connection_events: [],
  recent_serial: {
    tx_hex: '',
    tx_ascii: '',
    rx_hex: '',
    rx_ascii: '',
  },
  known_issues: [],
};

beforeEach(() => {
  vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue(snapshot);
  vi.mocked(feedbackService.saveReport).mockResolvedValue({
    path: '/tmp/beambench-report-connectivity.json',
    size_bytes: 1024,
  });
  vi.mocked(feedbackService.getProtocolCaptureStatus).mockResolvedValue({
    active: false,
    listen_addr: null,
    mode: null,
    started_at: null,
    bytes_captured: 0,
    frames_captured: 0,
    connections: 0,
    redacted_items_count: 0,
    max_bytes: 16 * 1024 * 1024,
    truncated: false,
    output_path: null,
  });
  vi.mocked(feedbackService.startProtocolCapture).mockResolvedValue({
    active: true,
    listen_addr: '127.0.0.1:41234',
    mode: { kind: 'tcp_proxy', target_host: '192.168.1.50', target_port: 8080, listen_port: null },
    started_at: '2026-05-15T12:00:00Z',
    bytes_captured: 0,
    frames_captured: 0,
    connections: 0,
    redacted_items_count: 0,
    max_bytes: 16 * 1024 * 1024,
    truncated: false,
    output_path: '/tmp/protocol-capture.zip',
  });
  vi.mocked(feedbackService.stopProtocolCapture).mockResolvedValue({
    output_path: '/tmp/protocol-capture.zip',
    bytes_captured: 256,
    frames_captured: 4,
    connections: 1,
    redacted_items_count: 3,
    preview_lines: [],
    truncated: false,
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

describe('ConnectionDiagnosticsPanel', () => {
  it.each([
    [true, false, true],
    [true, true, false],
    [false, false, false],
  ])('restricts service tools to local development (DEV = %s, remote = %s)', async (dev, remote, show) => {
    const initialRemote = useRemoteHostStore.getState();
    const initial = useMachineStore.getState();
    vi.stubEnv('DEV', dev);
    try {
      useRemoteHostStore.setState({ enabled: remote });
      useMachineStore.setState({ sessionState: 'ready', runtimeControllerModel: 'bsl' });
      render(<ConnectionDiagnosticsPanel />);
      await screen.findByText('No GRBL response.');
      const tools = screen.queryByRole('region', { name: 'Service tools' });
      expect(Boolean(tools)).toBe(show);
    } finally {
      cleanup();
      vi.unstubAllEnvs();
      useMachineStore.setState(initial, true);
      useRemoteHostStore.setState(initialRemote, true);
    }
  });

  it('shows BRLTTY guidance only for the diagnostic warning, with stop and restore kept separate', async () => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue({
      ...snapshot,
      system: { os: 'linux', os_version: 'Linux Mint 21.3', arch: 'x86_64', brltty_running: true, brltty_version: '6.4-4ubuntu3' },
      known_issues: [{ code: 'linux_brltty_possible_conflict', severity: 'warning', message: 'Backend fallback' }],
    });
    render(<ConnectionDiagnosticsPanel />);
    const summary = await screen.findByText('Troubleshoot BRLTTY');
    const details = summary.closest('details')!;
    expect(details.open).toBe(false);
    fireEvent.click(summary);
    expect(details.open).toBe(true);
    expect(screen.getByText(/It may be claiming the adapter/)).toBeDefined();
    expect(screen.getByText(/do not use braille/)).toBeDefined();
    expect(screen.getByText('sudo systemctl stop brltty.service')).toBeDefined();
    expect(screen.getByText('sudo systemctl start brltty.service')).toBeDefined();
    expect(screen.getByText('Linux Mint 21.3')).toBeDefined();
    expect(screen.getByText('BRLTTY 6.4-4ubuntu3')).toBeDefined();
    expect(feedbackService.saveReport).not.toHaveBeenCalled();
  });

  it('does not warn merely because BRLTTY is running', async () => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue({
      ...snapshot,
      system: { os: 'linux', arch: 'x86_64', brltty_running: true },
    });
    render(<ConnectionDiagnosticsPanel />);
    await screen.findByText('/dev/cu.usbserial-test');
    expect(screen.queryByText('Troubleshoot BRLTTY')).toBeNull();
  });

  it('opens a connectivity report dialog request from Send to Beam Bench', async () => {
    const openHandler = vi.fn();
    window.addEventListener('beam-bench-open-feedback-report', openHandler);

    render(<ConnectionDiagnosticsPanel />);
    expect(await screen.findByText('/dev/cu.usbserial-test')).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));

    expect(openHandler).toHaveBeenCalledWith(expect.objectContaining({
      detail: expect.objectContaining({
        kind: 'connectivity',
        title: 'Connection problem',
      }),
    }));
    window.removeEventListener('beam-bench-open-feedback-report', openHandler);
  });

  it('uses a neutral report title after connecting and offers explicit output recovery', async () => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue({
      ...snapshot,
      machine: {...snapshot.machine, connected:true, session_state:'connected', run_state:'idle'},
      known_issues:[{code:'controller_output_unconfirmed', severity:'warning', message:'Enabled at zero'}],
    });
    const handler=vi.fn();
    window.addEventListener('beam-bench-open-feedback-report',handler);
    try {
      render(<ConnectionDiagnosticsPanel />);
      expect(await screen.findByRole('button',{name:/M5 S0/})).toBeDefined();
      fireEvent.click(screen.getByRole('button',{name:'Send to Beam Bench'}));
      expect(handler).toHaveBeenCalledWith(expect.objectContaining({
        detail:expect.objectContaining({title:'Connection diagnostics'}),
      }));
    } finally {
      window.removeEventListener('beam-bench-open-feedback-report', handler);
    }
  });

  it('stops polling when unmounted', async () => {
    const clearIntervalSpy = vi.spyOn(window, 'clearInterval');
    const { unmount } = render(<ConnectionDiagnosticsPanel />);
    await screen.findByText('/dev/cu.usbserial-test');
    expect(feedbackService.getConnectionDiagnostics).toHaveBeenCalledTimes(1);

    unmount();
    await waitFor(() => expect(clearIntervalSpy).toHaveBeenCalled());
  });

  it('renders recent connection events when present', async () => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue({
      ...snapshot,
      connection_events: [{
        ts: '2026-05-15T12:00:00Z',
        stage: 'banner_timeout',
        port_name: '/dev/cu.usbserial-test',
        baud_rate: 115200,
        message: null,
        error: 'Timeout waiting for GRBL banner',
      }],
    });

    render(<ConnectionDiagnosticsPanel />);

    expect(await screen.findByText('Connection events')).toBeDefined();
    expect(await screen.findByText(/banner_timeout/)).toBeDefined();
    expect(await screen.findByText(/Timeout waiting for GRBL banner/)).toBeDefined();
  });

  it('keeps Protocol Capture collapsed by default and supports starting, stopping, and revealing a redacted bundle', async () => {
    render(<ConnectionDiagnosticsPanel />);
    await screen.findByText('/dev/cu.usbserial-test');

    const toggle = screen.getByRole('button', { name: 'Protocol Capture (Opt-In)' });
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByRole('button', { name: 'Start Capture' })).toBeNull();

    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');

    const targetInput = screen.getByPlaceholderText('192.168.1.50:8080');
    fireEvent.change(targetInput, { target: { value: '192.168.1.50:8080' } });
    fireEvent.click(screen.getByRole('button', { name: 'Start Capture' }));

    await waitFor(() => {
      expect(feedbackService.startProtocolCapture).toHaveBeenCalledWith({
        mode: {
          kind: 'tcp_proxy',
          target_host: '192.168.1.50',
          target_port: 8080,
          listen_port: null,
        },
      });
    });

    expect(await screen.findByText('Listening on 127.0.0.1:41234')).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: 'Stop & Save Redacted Bundle' }));
    await waitFor(() => {
      expect(feedbackService.stopProtocolCapture).toHaveBeenCalledTimes(1);
    });

    expect(await screen.findByText('/tmp/protocol-capture.zip')).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Reveal Bundle' }));
    await waitFor(() => {
      expect(feedbackService.revealReport).toHaveBeenCalledWith('/tmp/protocol-capture.zip');
    });
  });
});
