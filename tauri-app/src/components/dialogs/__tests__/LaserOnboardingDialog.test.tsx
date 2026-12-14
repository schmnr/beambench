import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { LaserOnboardingDialog } from '../LaserOnboardingDialog';
import { onboardingService } from '../../../services/onboardingService';
import { feedbackService } from '../../../services/feedbackService';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { OnboardingTriageResult } from '../../../types/onboarding';

vi.mock('../../../services/onboardingService', () => ({
  onboardingService: {
    captureBaseline: vi.fn(),
    captureAttached: vi.fn(),
    setExcludedDevices: vi.fn(),
    stageDossier: vi.fn(),
    runSafeProbe: vi.fn(),
    rememberLaser: vi.fn(),
    dismissNotice: vi.fn(),
    listLasers: vi.fn(),
    forgetLaser: vi.fn(),
    clearSession: vi.fn(),
  },
}));

vi.mock('../../../services/feedbackService', () => ({
  feedbackService: {
    previewReport: vi.fn(),
    submitReport: vi.fn(),
    saveReport: vi.fn(),
    revealReport: vi.fn(),
  },
}));

const serialDiffTriage: OnboardingTriageResult = {
  tier: 'known_transport_needs_review',
  summary_code: 'onboarding.triage.serial_needs_probe',
  matched_adapter: null,
  driver_warning_code: null,
  diff: {
    usb_devices: [
      {
        vendor_id: 0x1a86,
        product_id: 0x7523,
        device_class: 0xff,
        device_subclass: 0,
        device_protocol: 0,
        manufacturer: 'WCH',
        product: 'USB Serial',
        interfaces: [],
        bus_id: '1',
        port_numbers: [2],
        driver: null,
        known_hint: null,
      },
    ],
    serial_ports: [
      {
        port_name: 'COM5',
        vid: 0x1a86,
        pid: 0x7523,
        manufacturer: 'WCH',
        description: 'USB-SERIAL CH340',
        driver: null,
      },
    ],
    cameras: [],
    network_interfaces: [],
    unchanged_count: 3,
  },
  fingerprint: {
    key: 'serial:1a86:7523',
    transport: 'serial',
    vendor_id: 0x1a86,
    product_id: 0x7523,
    generic_bridge: true,
    reply_signature: null,
  },
  probe_transcript: [],
  parsed_grbl_settings: null,
};

const unknownUsbTriage: OnboardingTriageResult = {
  tier: 'unknown_protocol',
  summary_code: 'onboarding.triage.unknown_usb',
  matched_adapter: null,
  driver_warning_code: null,
  diff: {
    usb_devices: [
      {
        vendor_id: 0x1234,
        product_id: 0x5678,
        device_class: 0xff,
        device_subclass: 0,
        device_protocol: 0,
        manufacturer: 'Acme',
        product: 'Mystery Laser',
        interfaces: [],
        bus_id: '1',
        port_numbers: [3],
        driver: null,
        known_hint: null,
      },
      {
        vendor_id: 0x05ac,
        product_id: 0x12a8,
        device_class: 0x00,
        device_subclass: 0,
        device_protocol: 0,
        manufacturer: 'PhoneCo',
        product: 'Unrelated Phone',
        interfaces: [],
        bus_id: '1',
        port_numbers: [4],
        driver: null,
        known_hint: null,
      },
    ],
    serial_ports: [],
    cameras: [],
    network_interfaces: [],
    unchanged_count: 2,
  },
  fingerprint: {
    key: 'usb:1234:5678',
    transport: 'raw_usb',
    vendor_id: 0x1234,
    product_id: 0x5678,
    generic_bridge: false,
    reply_signature: null,
  },
  probe_transcript: [],
  parsed_grbl_settings: null,
};

const emptyTriage: OnboardingTriageResult = {
  tier: 'no_device_detected',
  summary_code: 'onboarding.triage.no_device',
  matched_adapter: null,
  driver_warning_code: null,
  diff: {
    usb_devices: [],
    serial_ports: [],
    cameras: [],
    network_interfaces: [],
    unchanged_count: 2,
  },
  fingerprint: null,
  probe_transcript: [],
  parsed_grbl_settings: null,
};

describe('LaserOnboardingDialog', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useRemoteHostStore.setState({ enabled: false });
    vi.mocked(onboardingService.clearSession).mockResolvedValue(undefined);
    useOnboardingStore.getState().reset();
    vi.mocked(onboardingService.captureBaseline).mockResolvedValue(3);
    vi.mocked(onboardingService.stageDossier).mockResolvedValue(undefined);
    vi.mocked(onboardingService.rememberLaser).mockResolvedValue({
      id: 'laser-1',
      fingerprint: unknownUsbTriage.fingerprint!,
      brand_and_model: 'Acme 20W',
      first_seen: '2026-12-13T10:00:00Z',
      last_report_sent: '2026-12-13T10:01:00Z',
      dismissed_notice_version: null,
      wave_done: 0,
      recordings_sent: [],
      steps_passed: [],
    });
    vi.mocked(feedbackService.previewReport).mockResolvedValue({
      schema_version: 2,
      kind: 'connectivity',
      created_at: '2026-12-13T10:01:00Z',
      client: { app_version: '0.2.52', build_target: 'test', git_sha: 'abc' },
      system: { os: 'macos', arch: 'aarch64' },
      machine: { connected: false, session_state: 'unknown' },
      ports_detected: [],
      connection_events: [],
      recent_serial: { tx_hex: '', tx_ascii: '', rx_hex: '', rx_ascii: '' },
      recent_logs: [
        {
          ts: '2026-12-13T10:01:00Z',
          level: 'info',
          target: 'machine_onboarding',
          message: '{"kind":"usb","device":{"product":"Mystery Laser"}}',
        },
      ],
      recent_panics: [],
      known_issues: [],
      project_file_attached: false,
    });
    vi.mocked(feedbackService.submitReport).mockResolvedValue({ report_id: 'RPT-1234' });
  });

  afterEach(() => {
    cleanup();
    useRemoteHostStore.setState({ enabled: false });
  });

  it('walks the full flow for a known serial controller', async () => {
    const onClose = vi.fn();
    const onSetup = vi.fn();
    vi.mocked(onboardingService.captureAttached).mockResolvedValue(serialDiffTriage);
    vi.mocked(onboardingService.runSafeProbe).mockResolvedValue({
      ...serialDiffTriage,
      tier: 'known_protocol',
      summary_code: 'onboarding.triage.known_protocol',
      matched_adapter: 'grbl',
      probe_transcript: [
        {
          baud: 115200,
          sent: '?',
          reply_printable: '<Idle|MPos:0,0,0>',
          reply_hex: '3c 49 64 6c 65',
          outcome: 'recognized',
        },
      ],
    });

    render(<LaserOnboardingDialog onClose={onClose} onSetupKnownController={onSetup} />);

    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-scan-after-btn')).toBeTruthy());

    fireEvent.click(screen.getByTestId('onboarding-scan-after-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-ask-laser-btn')).toBeTruthy());

    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    await waitFor(() => expect(onboardingService.runSafeProbe).toHaveBeenCalledWith('COM5'));
    await waitFor(() => expect(screen.getByTestId('onboarding-setup-known-btn')).toBeTruthy());

    fireEvent.click(screen.getByTestId('onboarding-setup-known-btn'));
    expect(onSetup).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('handles an unresponsive serial port and completes dossier submission', async () => {
    vi.mocked(onboardingService.captureAttached).mockResolvedValue(serialDiffTriage);
    vi.mocked(onboardingService.runSafeProbe).mockResolvedValue({
      ...serialDiffTriage,
      tier: 'unknown_protocol',
      summary_code: 'onboarding.triage.serial_silent',
      matched_adapter: null,
      probe_transcript: [
        { baud: 115200, sent: '?', reply_printable: '', reply_hex: '', outcome: 'silent' },
      ],
    });

    render(<LaserOnboardingDialog onClose={vi.fn()} />);

    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-scan-after-btn')).toBeTruthy());
    fireEvent.click(screen.getByTestId('onboarding-scan-after-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-ask-laser-btn')).toBeTruthy());

    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-probe-summary')).toBeTruthy());

    fireEvent.click(screen.getByTestId('onboarding-continue-dossier-btn'));
    fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'Silent 10W' } });
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));

    await waitFor(() => expect(screen.getByTestId('onboarding-review-step')).toBeTruthy());
    // Project file attachment box must not exist in onboarding review.
    expect(screen.queryByText(/Include open project/i)).toBeNull();

    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-sent-step')).toBeTruthy());
    expect(onboardingService.rememberLaser).toHaveBeenCalledOnce();
    expect(screen.getByText('RPT-1234')).toBeTruthy();
  });

  it('never probes an unknown USB controller and drops an unticked device from the report', async () => {
    const onClose = vi.fn();
    vi.mocked(onboardingService.captureAttached).mockResolvedValue(unknownUsbTriage);
    vi.mocked(onboardingService.setExcludedDevices).mockResolvedValue({
      ...unknownUsbTriage,
      diff: {
        ...unknownUsbTriage.diff,
        usb_devices: [unknownUsbTriage.diff.usb_devices[0]],
      },
    });

    render(<LaserOnboardingDialog onClose={onClose} />);

    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-scan-after-btn')).toBeTruthy());
    fireEvent.click(screen.getByTestId('onboarding-scan-after-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-found-step')).toBeTruthy());

    expect(screen.queryByTestId('onboarding-ask-laser-btn')).toBeNull();
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();

    // Untick the unrelated phone.
    fireEvent.click(screen.getByTestId('onboarding-diff-checkbox-usb:1:4:05ac:12a8'));
    await waitFor(() =>
      expect(onboardingService.setExcludedDevices).toHaveBeenCalledWith(['usb:1:4:05ac:12a8']),
    );

    fireEvent.click(screen.getByTestId('onboarding-continue-dossier-btn'));
    fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'Acme 20W' } });
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-review-step')).toBeTruthy());

    // Closing before submit must not remember the laser.
    fireEvent.click(screen.getByLabelText(/close/i));
    expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('retries cleanly when nothing new is found on the first attached scan', async () => {
    vi.mocked(onboardingService.captureAttached)
      .mockResolvedValueOnce(emptyTriage)
      .mockResolvedValueOnce(unknownUsbTriage);

    render(<LaserOnboardingDialog onClose={vi.fn()} />);

    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-scan-after-btn')).toBeTruthy());
    fireEvent.click(screen.getByTestId('onboarding-scan-after-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-rescan-btn')).toBeTruthy());

    fireEvent.click(screen.getByTestId('onboarding-rescan-btn'));
    await waitFor(() =>
      expect(screen.getByTestId('onboarding-continue-dossier-btn')).toBeTruthy(),
    );
  });

  it('blocks scanning with a plain message in remote mode', () => {
    useRemoteHostStore.setState({ enabled: true });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);

    expect(screen.getByTestId('onboarding-remote-mode-warning').textContent).toContain(
      'Switch remote mode off to scan this computer',
    );
    expect(
      (screen.getByTestId('onboarding-scan-before-btn') as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it('allows Wi-Fi or network lasers to skip scanning and submit without remembering a USB fingerprint', async () => {
    render(<LaserOnboardingDialog onClose={vi.fn()} />);

    fireEvent.click(screen.getByTestId('onboarding-network-skip-btn'));
    fireEvent.change(screen.getByTestId('onboarding-model-input'), {
      target: { value: 'NetLaser Pro' },
    });
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-review-step')).toBeTruthy());

    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await waitFor(() => expect(screen.getByTestId('onboarding-sent-step')).toBeTruthy());
    expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
  });
});
