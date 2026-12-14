import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useMachineStore } from '../../../stores/machineStore';
import { LaserOnboardingDialog } from '../LaserOnboardingDialog';
import { onboardingService } from '../../../services/onboardingService';
import { feedbackService } from '../../../services/feedbackService';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { OnboardingTriageResult } from '../../../types/onboarding';

vi.mock('../../../services/onboardingService', () => ({
  onboardingService: {
    captureBaseline: vi.fn(),
    createDraftProfile: vi.fn(),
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
    previewOnboardingReport: vi.fn(),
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

  it('offers a retry when no port could be opened', async () => {
    useOnboardingStore.setState({ step: 'found', triage: serialDiffTriage, rawDiff: serialDiffTriage.diff });
    vi.mocked(onboardingService.runSafeProbe).mockResolvedValueOnce({
      ...serialDiffTriage, summary_code: 'onboarding.triage.serial_unavailable',
      probe_transcript: [{ baud: 115200, sent: '?', reply_printable: '', reply_hex: '', outcome: 'open_failed' }],
    }).mockResolvedValueOnce({
      ...serialDiffTriage, tier: 'known_protocol', summary_code: 'onboarding.triage.known_protocol',
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    expect((await screen.findByRole('alert')).textContent).toContain('Could not open COM5');
    expect(screen.queryByTestId('onboarding-probe-summary')).toBeNull();
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    await screen.findByTestId('onboarding-setup-known-btn');
    expect(onboardingService.runSafeProbe).toHaveBeenCalledTimes(2);
  });

  it('requires a fresh scan if the selected device changed', async () => {
    useOnboardingStore.setState({ step: 'found', scanPhase: 'after', triage: serialDiffTriage, rawDiff: serialDiffTriage.diff });
    vi.mocked(onboardingService.runSafeProbe).mockRejectedValueOnce('[onboarding_no_baseline] Device changed');
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    await screen.findByTestId('onboarding-scan-before-btn');
    expect(useOnboardingStore.getState().triage).toBeNull();
  });

  it('takes a new baseline after backing out of network review', async () => {
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    await screen.findByTestId('onboarding-scan-after-btn');
    fireEvent.click(screen.getByTestId('onboarding-network-skip-btn'));
    fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'Test' } });
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    await screen.findByTestId('onboarding-review-step');
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    await screen.findByTestId('onboarding-scan-after-btn');
    expect(onboardingService.captureBaseline).toHaveBeenCalledTimes(2);
    expect(useOnboardingStore.getState().networkOnly).toBe(false);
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

  it('opens on its first control, Close, at any step', () => {
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close' }));
    cleanup();
    useOnboardingStore.setState({ step: 'sent', submittedReportId: 'RPT-1', remembered: true });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close' }));
  });

  it('lists only the steps the network path visits', () => {
    useOnboardingStore.setState({ step: 'dossier', networkOnly: true });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    const list = within(screen.getByText('1. Find your laser').closest('ol')!);
    const steps = list.getAllByRole('listitem').map((item) => item.textContent);
    expect(steps).toEqual(['1. Find your laser', '2. About your laser', '3. Review and send', '4. Sent']);
    expect(list.getByRole('listitem', { current: 'step' }).textContent).toBe('2. About your laser');
  });

  it('lists all five steps on the scan path', () => {
    useOnboardingStore.setState({ step: 'found', networkOnly: false, triage: serialDiffTriage, rawDiff: serialDiffTriage.diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    const list = within(screen.getByText('1. Find your laser').closest('ol')!);
    expect(list.getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      '1. Find your laser', '2. What was found', '3. About your laser', '4. Review and send', '5. Sent',
    ]);
    expect(list.getByRole('listitem', { current: 'step' }).textContent).toBe('2. What was found');
  });

  it('ignores the result of an attached scan after closing', async () => {
    let finish!: (result: OnboardingTriageResult) => void;
    vi.mocked(onboardingService.captureAttached).mockImplementationOnce(
      () => new Promise((resolve) => { finish = resolve; }),
    );
    const pending = useOnboardingStore.getState().captureAttached();
    await waitFor(() => expect(onboardingService.captureAttached).toHaveBeenCalled());
    useOnboardingStore.getState().reset();
    finish(serialDiffTriage);
    await pending;
    expect(useOnboardingStore.getState()).toMatchObject({ step: 'scan', triage: null, busy: false });
  });

  it('locks probing and navigation until the exclusion is acknowledged', async () => {
    let finish!: (result: OnboardingTriageResult) => void;
    vi.mocked(onboardingService.setExcludedDevices).mockImplementationOnce(
      () => new Promise((resolve) => { finish = resolve; }),
    );
    useOnboardingStore.setState({ step: 'found', triage: serialDiffTriage, rawDiff: serialDiffTriage.diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-diff-checkbox-serial:COM5'));
    await waitFor(() => expect(onboardingService.setExcludedDevices).toHaveBeenCalled());
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    fireEvent.click(screen.getByTestId('onboarding-skip-probe-btn'));
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    expect(useOnboardingStore.getState().step).toBe('found');
    await act(async () => finish(emptyTriage));
    expect(screen.queryByTestId('onboarding-ask-laser-btn')).toBeNull();
  });

  it('requires an explicit port choice for multiple serial endpoints', async () => {
    const diff = { ...serialDiffTriage.diff, serial_ports: [{ port_name: 'COM1' }, { port_name: 'COM5' }] };
    useOnboardingStore.setState({ step: 'found', triage: { ...serialDiffTriage, diff }, rawDiff: diff });
    vi.mocked(onboardingService.runSafeProbe).mockResolvedValueOnce(emptyTriage);
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    const ask = screen.getByTestId('onboarding-ask-laser-btn') as HTMLButtonElement;
    expect(ask.disabled).toBe(true);
    fireEvent.click(screen.getByTestId('onboarding-port'));
    fireEvent.click(screen.getByRole('option', { name: 'COM5' }));
    fireEvent.click(ask);
    await screen.findByTestId('onboarding-rescan-btn');
    expect(onboardingService.runSafeProbe).toHaveBeenCalledExactlyOnceWith('COM5');
  });

  it.each([true, false])('distinguishes offline save from sending (network only %s)', async (networkOnly) => {
    useOnboardingStore.setState({ step: 'review', networkOnly, triage: networkOnly ? null : serialDiffTriage });
    vi.mocked(feedbackService.saveReport).mockResolvedValueOnce({ path: 'local.json', size_bytes: 12 });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-save-file-btn'));
    expect(await screen.findByText('Report Saved')).toBeTruthy();
    expect(screen.getByText(/Nothing was sent/)).toBeTruthy();
    expect(screen.getByText('local.json')).toBeTruthy();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
    if (networkOnly) expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
    else expect(onboardingService.rememberLaser).toHaveBeenCalledWith(serialDiffTriage.fingerprint, expect.anything(), false);
    fireEvent.click(screen.getByRole('button', { name: 'Review and send' }));
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    expect(await screen.findByText('RPT-1234')).toBeTruthy();
    expect(screen.queryByText('local.json')).toBeNull();
    if (!networkOnly) expect(onboardingService.rememberLaser).toHaveBeenLastCalledWith(serialDiffTriage.fingerprint, expect.anything(), true);
  });

  it.each(['save', 'submit'])('keeps the %s receipt when local persistence fails', async (action) => {
    useOnboardingStore.setState({ step: 'review', triage: serialDiffTriage });
    vi.mocked(onboardingService.rememberLaser).mockRejectedValueOnce('disk full');
    vi.mocked(feedbackService.saveReport).mockResolvedValue({ path: 'receipt.json', size_bytes: 1 });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId(action === 'save' ? 'onboarding-save-file-btn' : 'onboarding-submit-btn'));
    expect(await screen.findByText(/could not remember/)).toBeTruthy();
    expect(screen.getByText(action === 'save' ? 'receipt.json' : 'RPT-1234')).toBeTruthy();
    expect(screen.queryByTestId('onboarding-submit-btn')).toBeNull();
  });

  it('shows the complete sanitized submission, including notes and reply address', async () => {
    useOnboardingStore.setState({ step: 'review', replyToEmail: 'reply@example.org' });
    vi.mocked(feedbackService.previewOnboardingReport).mockResolvedValueOnce({
      notes: 'Sanitized text', reply_to_email: 'reply@example.org', bundle: { recent_logs: [] },
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-preview-toggle'));
    const preview = await screen.findByTestId('onboarding-preview-json');
    expect(preview.textContent).toContain('Sanitized text');
    expect(preview.textContent).toContain('reply@example.org');
    expect(preview.textContent).toContain('recent_logs');
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  function knownController(power = 1000) {
    const triage: OnboardingTriageResult = {
      ...serialDiffTriage, tier: 'known_protocol', matched_adapter: 'grbl',
      parsed_grbl_settings: { travel_x_mm: 300, travel_y_mm: 200, s_value_max: power },
      probe_transcript: [{ baud: 115200, sent: '?', reply_hex: '', reply_printable: 'Idle', outcome: 'recognized' }],
    };
    useOnboardingStore.setState({ step: 'found', probedPort: 'COM5', triage, rawDiff: triage.diff });
  }

  it('discards the expired scan and draft while preserving typed laser details', async () => {
    knownController();
    useOnboardingStore.getState().updateDossier({ brand_and_model: 'Demo' });
    useOnboardingStore.setState({ baselineCount: 3, scanPhase: 'after', excludedItemKeys: ['usb:other'] });
    vi.mocked(onboardingService.createDraftProfile).mockRejectedValueOnce('[onboarding_no_baseline] Device changed');
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(useOnboardingStore.getState().draftInput).toBeTruthy();
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    fireEvent.click(screen.getByTestId('draft-save'));
    await waitFor(() => expect(useOnboardingStore.getState().step).toBe('scan'));
    expect(useOnboardingStore.getState()).toMatchObject({
      baselineCount: null, scanPhase: 'before', excludedItemKeys: [], rawDiff: null, triage: null,
      probedPort: null, draftInput: null, delivering: false, dossier: { brand_and_model: 'Demo' },
    });
  });

  it('explains disabled laser mode before saving without changing the controller', () => {
    knownController();
    const triage = useOnboardingStore.getState().triage!;
    useOnboardingStore.setState({
      triage: { ...triage, parsed_grbl_settings: { ...triage.parsed_grbl_settings, laser_mode: false } },
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    expect(screen.getByText(/Laser mode is off/)).toBeTruthy();
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
  });

  it('keeps private draft edits across Back without filling in cleared dimensions or report fields', () => {
    knownController();
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    fireEvent.change(screen.getByLabelText('Brand and model'), { target: { value: ' My draft ' } });
    fireEvent.change(screen.getByLabelText('Width'), { target: { value: '120.5' } });
    fireEvent.change(screen.getByLabelText('Height'), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(useOnboardingStore.getState().dossier).toMatchObject({ brand_and_model: '', workspace_mm: null });
    fireEvent.click(screen.getByTestId('onboarding-send-details-anyway-btn'));
    expect((screen.getByLabelText('Brand and model') as HTMLInputElement).value).toBe('');
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    expect((screen.getByLabelText('Brand and model') as HTMLInputElement).value).toBe(' My draft ');
    expect((screen.getByLabelText('Width') as HTMLInputElement).value).toBe('120.5');
    expect((screen.getByLabelText('Height') as HTMLInputElement).value).toBe('');
    expect((screen.getByTestId('draft-save') as HTMLButtonElement).disabled).toBe(true);
    expect(onboardingService.createDraftProfile).not.toHaveBeenCalled();
  });

  it.each(['probe', 'selection', 'dossier', 'session'])('clears draft edits after a new %s', async (change) => {
    knownController();
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    fireEvent.change(screen.getByLabelText('Width'), { target: { value: '100' } });
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    const store = useOnboardingStore.getState();
    await act(async () => {
      if (change === 'probe') {
        vi.mocked(onboardingService.runSafeProbe).mockResolvedValueOnce({ ...store.triage! });
        await store.runSafeProbe('COM5');
      } else if (change === 'selection') {
        vi.mocked(onboardingService.setExcludedDevices).mockResolvedValueOnce({ ...store.triage! });
        await store.toggleItemIncluded('usb:other');
      } else if (change === 'dossier') {
        store.updateDossier({ workspace_mm: [150, 120] });
      } else {
        store.reset();
        knownController();
      }
    });
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    expect((screen.getByLabelText('Width') as HTMLInputElement).value).toBe(change === 'dossier' ? '150' : '300');
  });

  it('shows the conservative sizes and sends only the selected controller and explicit profile details', async () => {
    knownController();
    const load = vi.spyOn(useMachineStore.getState(), 'loadProfiles').mockResolvedValue(undefined);
    const create = vi.mocked(onboardingService.createDraftProfile);
    create.mockResolvedValue({ id: 'new', name: 'Demo (draft)', bed_width_mm: 250, bed_height_mm: 200 });
    const onSetup = vi.fn();
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={onSetup} />);
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    const save = screen.getByTestId('draft-save');
    expect((save as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByLabelText('Brand and model'), { target: { value: 'Demo' } });
    fireEvent.change(screen.getByLabelText('Width'), { target: { value: '250' } });
    fireEvent.change(screen.getByLabelText('Height'), { target: { value: '400' } });
    expect(screen.getByTestId('draft-size-warning').textContent).toContain('250 × 200');
    fireEvent.click(save);
    expect(await screen.findByText('Demo (draft)')).toBeTruthy();
    expect(load).toHaveBeenCalledOnce();
    load.mockRestore();
    expect(create).toHaveBeenCalledTimes(1);
    expect(create).toHaveBeenCalledWith(expect.objectContaining({
      brand_and_model: 'Demo', workspace_mm: [250, 400],
    }), expect.objectContaining({ driver: 'grbl', baud: 115200, port: expect.objectContaining({ port_name: 'COM5' }) }));
    expect(onSetup).not.toHaveBeenCalled();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('keeps manual setup available if the probe did not find a GRBL power scale', () => {
    knownController(0);
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={vi.fn()} />);
    expect(screen.queryByTestId('onboarding-draft-btn')).toBeNull();
    expect(screen.getByText(/valid \$30/)).toBeTruthy();
    expect((screen.getByTestId('onboarding-setup-known-btn') as HTMLButtonElement).disabled).toBe(false);
  });

  it('allows stopping the simulation and never treats simulated results as real checks', () => {
    knownController();
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-simulate-btn'));
    fireEvent.click(screen.getByTestId('simulation-run'));
    fireEvent.click(screen.getByTestId('simulation-stop'));
    expect(screen.getByTestId('simulation-stopped')).toBeTruthy();
    expect(screen.queryByTestId('simulation-run')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(screen.getByText('1 / 5')).toBeTruthy();
    expect(screen.getByTestId('simulation-run')).toBeTruthy();
    expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('clears a failed rehearsal and keeps the chosen controller on retry', () => {
    vi.useFakeTimers();
    try {
      knownController();
      const triage = useOnboardingStore.getState().triage!;
      useOnboardingStore.setState({ step: 'simulate', triage: { ...triage, matched_adapter: 'marlin' } });
      render(<LaserOnboardingDialog onClose={vi.fn()} />);
      fireEvent.click(screen.getByTestId('simulation-run'));
      act(() => vi.runAllTimers());
      fireEvent.click(screen.getByTestId('simulation-yes'));
      expect(screen.getByTestId('simulation-failed')).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
      expect(screen.queryByText(/M115/)).toBeNull();
      fireEvent.click(screen.getByTestId('simulation-run'));
      act(() => vi.runAllTimers());
      expect(screen.getByText(/M115.*Marlin/)).toBeTruthy();
      expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it('walks five simulated checks, one at a time, without a physical device', () => {
    vi.useFakeTimers();
    try {
      render(<LaserOnboardingDialog onClose={vi.fn()} />);
      fireEvent.click(screen.getByTestId('onboarding-simulate-btn'));
      for (const answer of ['no', 'yes', 'no', 'yes', 'yes']) {
        fireEvent.click(screen.getByTestId('simulation-run'));
        act(() => vi.runAllTimers());
        fireEvent.click(screen.getByTestId('simulation-' + answer));
      }
      expect(screen.getByTestId('simulation-complete')).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
      expect(screen.getByText('1 / 5')).toBeTruthy();
      expect(screen.getByTestId('simulation-run')).toBeTruthy();
      expect(onboardingService.captureBaseline).not.toHaveBeenCalled();
      expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
      expect(feedbackService.submitReport).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it('keeps the smaller entered work area when returning from laser details', () => {
    knownController();
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-send-details-anyway-btn'));
    fireEvent.change(screen.getByLabelText('Width'), { target: { value: '150' } });
    fireEvent.change(screen.getByLabelText('Height'), { target: { value: '100' } });
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    fireEvent.click(screen.getByTestId('onboarding-draft-btn'));
    expect((screen.getByLabelText('Width') as HTMLInputElement).value).toBe('150');
    expect((screen.getByLabelText('Height') as HTMLInputElement).value).toBe('100');
  });

  const remembered = {
    id: 'sample', brand_and_model: 'Sample', fingerprint: unknownUsbTriage.fingerprint!,
    first_seen: '2026-01-01', recordings_sent: [], steps_passed: [], wave_done: 1,
  };
  const notice = { laser_id: remembered.id, new_steps: ['low_power_mark' as const], new_recording_requests: [] };

  it('offers a simulation from the first check after matching an unsupported laser', () => {
    useOnboardingStore.setState({ step: 'found', triage: unknownUsbTriage, rawDiff: unknownUsbTriage.diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} resumeLaser={remembered} news={notice} />);
    expect(screen.getByTestId('onboarding-next').textContent).toContain('cannot run this check');
    const list = within(screen.getByText('1. Find your laser').closest('ol')!);
    expect(list.getAllByRole('listitem')).toHaveLength(2);
    expect(screen.queryByTestId('onboarding-continue-dossier-btn')).toBeNull();
    fireEvent.click(screen.getByTestId('onboarding-simulate-btn'));
    expect(screen.getByText('Read status')).toBeTruthy();
    expect(screen.getByText(/Simulation only/)).toBeTruthy();
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
  });

  it('labels a recording request as unavailable without sending users to another report', () => {
    useOnboardingStore.setState({ step: 'found', triage: unknownUsbTriage, rawDiff: unknownUsbTriage.diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} resumeLaser={remembered} news={{
      ...notice, new_steps: [], new_recording_requests: [{
        id: 'request', title_key: 'dialog.onboarding.read_status', instruction_key: 'instructions', max_seconds: 10,
      }],
    }} />);
    expect(screen.getByTestId('onboarding-next').textContent).toContain('Recording is not available');
    expect(screen.queryByTestId('onboarding-continue-dossier-btn')).toBeNull();
    expect(screen.queryByText('instructions')).toBeNull();
  });

  it('finds a remembered serial port behind another adapter and still requires a matching probe', async () => {
    const port = serialDiffTriage.diff.serial_ports[0];
    const diff = { ...serialDiffTriage.diff, serial_ports: [{ ...port, port_name: 'COM4', pid: 1 }, port] };
    const fingerprint = { ...serialDiffTriage.fingerprint!, reply_signature: '[VER:1.1h:]' };
    const first = { ...serialDiffTriage.fingerprint!, product_id: 1, key: 'serial:1a86:0001' };
    knownController();
    const confirmed = { ...useOnboardingStore.getState().triage!, fingerprint, diff };
    vi.mocked(onboardingService.runSafeProbe).mockResolvedValueOnce(confirmed);
    useOnboardingStore.setState({
      triage: { ...serialDiffTriage, diff, fingerprint: first }, rawDiff: diff, probedPort: null,
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={vi.fn()}
      resumeLaser={{ ...remembered, fingerprint }} news={notice} />);
    expect(screen.queryByTestId('onboarding-setup-known-btn')).toBeNull();
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    expect(await screen.findByTestId('onboarding-setup-known-btn')).toBeTruthy();
    expect(onboardingService.runSafeProbe).toHaveBeenCalledExactlyOnceWith('COM5');
  });

  it.each([null, ' ', '[VER:1.0:]'])('rejects an unconfirmed shared bridge signature %s', (reply_signature) => {
    knownController();
    const triage = useOnboardingStore.getState().triage!;
    const fingerprint = { ...serialDiffTriage.fingerprint!, reply_signature: '[VER:1.1h:]' };
    useOnboardingStore.setState({ triage: { ...triage, fingerprint: { ...fingerprint, reply_signature } } });
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={vi.fn()}
      resumeLaser={{ ...remembered, fingerprint }} news={notice} />);
    expect(screen.queryByTestId('onboarding-next')).toBeNull();
    expect(screen.queryByTestId('onboarding-setup-known-btn')).toBeNull();
    expect(screen.queryByTestId('onboarding-draft-btn')).toBeNull();
    expect(screen.queryByTestId('onboarding-simulate-btn')).toBeNull();
    expect(screen.getByRole('alert').textContent).toContain('does not match');
    fireEvent.click(screen.getByTestId('onboarding-rescan-btn'));
    expect(screen.getByTestId('onboarding-scan-before-btn')).toBeTruthy();
  });

  it('offers discovery for a matching USB controller with no connection form', () => {
    const setup = vi.fn();
    const board = { ...unknownUsbTriage.diff.usb_devices[0], known_hint: 'bsl_sea_laser' };
    const diff = { ...unknownUsbTriage.diff, usb_devices: [board] };
    useOnboardingStore.setState({
      step: 'found', rawDiff: diff,
      triage: { ...unknownUsbTriage, diff, tier: 'known_protocol', matched_adapter: 'bsl' },
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={setup}
      resumeLaser={remembered} news={notice} />);
    fireEvent.click(screen.getByTestId('onboarding-setup-known-btn'));
    expect(setup).toHaveBeenCalledExactlyOnceWith({ kind: 'discovery' });
  });

  it('rejects a different known USB controller in the same scan as the remembered laser', () => {
    const diff = {
      ...unknownUsbTriage.diff,
      usb_devices: [...unknownUsbTriage.diff.usb_devices,
        { ...unknownUsbTriage.diff.usb_devices[0], known_hint: 'jcz_lmc', product_id: 0x1111 }],
    };
    useOnboardingStore.setState({
      step: 'found', rawDiff: diff,
      triage: { ...unknownUsbTriage, diff, tier: 'known_protocol', matched_adapter: 'jcz_lmc' },
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={vi.fn()}
      resumeLaser={remembered} news={notice} />);
    expect(screen.queryByTestId('onboarding-setup-known-btn')).toBeNull();
    expect(screen.getByRole('alert').textContent).toContain('does not match');
  });

  it('keeps the requested check with its remembered laser after confirming the fingerprint', () => {
    useOnboardingStore.setState({ step: 'found', triage: unknownUsbTriage, rawDiff: unknownUsbTriage.diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} resumeLaser={remembered}
      news={{ ...notice, new_steps: ['cold_start_status'] }} />);
    const next = screen.getByTestId('onboarding-next');
    expect(next.textContent).toContain('Sample');
    expect(next.textContent).toContain('Read status after power-up');
    act(() => useOnboardingStore.setState({ triage: serialDiffTriage, rawDiff: serialDiffTriage.diff }));
    expect(screen.queryByTestId('onboarding-next')).toBeNull();
    expect(screen.getByRole('alert').textContent).toContain('does not match');
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
  });
});
