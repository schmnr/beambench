import { DiscoverySetup, DiscoveryReminder } from '../onboarding/DiscoverySetup';
import { invoke } from '../../../services/invoke';
vi.mock('../../../services/invoke', async (original) => ({
  ...await original<typeof import('../../../services/invoke')>(), invoke: vi.fn(),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));

import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useMachineStore } from '../../../stores/machineStore';
import { LaserOnboardingDialog, OnboardingHost, useOnboardingHost } from '../LaserOnboardingDialog';
import { onboardingService } from '../../../services/onboardingService';
import { feedbackService } from '../../../services/feedbackService';
import { machineService } from '../../../services/machineService';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { chooseOption, selectedOptionLabel } from '../../../test-utils/selectHelpers';
import type { LaserFingerprint, OnboardingDossierInput, OnboardingTriageResult } from '../../../types/onboarding';

vi.mock('../../../services/onboardingService', () => ({
  onboardingService: {
    catalogPresets: vi.fn(async () => []),
    captureBaseline: vi.fn(),
    createDraftProfile: vi.fn(),
    captureAttached: vi.fn(),
    setExcludedDevices: vi.fn(),
    stageDossier: vi.fn(),
    stageGalvoReview: vi.fn(),
    stageJczReview: vi.fn(),
    galvoSetup: vi.fn(),
    artisanStatus: vi.fn(),
    runSafeProbe: vi.fn(),
    rememberLaser: vi.fn(),
    dismissNotice: vi.fn(),
    listLasers: vi.fn(),
    forgetLaser: vi.fn(),
    clearSession: vi.fn(),
    refreshLaserCatalog: vi.fn(),
  },
}));

vi.mock('../../../services/feedbackService', () => ({
  feedbackService: {
    previewOnboardingReport: vi.fn(),
    submitDiscoveryReport: vi.fn(),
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
    vi.mocked(feedbackService.submitDiscoveryReport).mockResolvedValue({ report_id: 'RPT-1234' });
    vi.mocked(feedbackService.submitReport).mockResolvedValue({ report_id: 'RPT-1234' });
  });

  afterEach(() => {
    cleanup();
    useRemoteHostStore.setState({ enabled: false });
  });

  it('refreshes the laser catalog when it opens, even with startup checks off', async () => {
    const { useAppStore } = await import('../../../stores/appStore');
    useAppStore.setState({ settings: { check_for_updates_on_startup: false } as never });
    vi.mocked(onboardingService.refreshLaserCatalog).mockRejectedValueOnce(new Error('offline'));
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    await act(async () => {});
    expect(onboardingService.refreshLaserCatalog).toHaveBeenCalledOnce();
    expect(screen.getByTestId('onboarding-scan-before-btn')).toBeTruthy();
  });

  it('carries a brand-only search through a manual report and offers a scan without losing the form', async () => {
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={vi.fn()} />);
    const search = () => screen.getByLabelText('Search by brand or model') as HTMLInputElement;
    await act(async () => { fireEvent.change(search(), { target: { value: 'Mecpow' } }); });
    expect(screen.getByText(/Add the model number/)).toBeTruthy();
    await act(async () => { fireEvent.click(screen.getByText('Report a laser without a scan')); });
    expect((screen.getByTestId('onboarding-model-input') as HTMLInputElement).value).toBe('Mecpow');
    fireEvent.change(screen.getByLabelText('Notes'), { target: { value: 'New machine' } });
    fireEvent.click(screen.getByTestId('onboarding-willing-to-test'));
    expect(screen.getByText(/Add an email/)).toBeTruthy();
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    await screen.findByTestId('onboarding-review-step');
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Find your laser' })); });
    expect(search().value).toBe('Mecpow');
    expect(useOnboardingStore.getState().dossier).toMatchObject({ notes: 'New machine', willing_to_test: true });
    expect(onboardingService.captureBaseline).not.toHaveBeenCalled();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  const s2Presets = [
    { id: 'acmer_s2_pro_36w', name: 'ACMER S2 Pro 36W' },
    { id: 'acmer_s2_pro_48w', name: 'ACMER S2 Pro 48W' },
    { id: 'acmer_s2', name: 'ACMER S2 (4W / 7W / 12W / 20W)' },
  ];

  it('keeps preset search available after an empty scan without treating a name as a connection', async () => {
    const setup = vi.fn();
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={setup} />);
    vi.mocked(onboardingService.captureAttached).mockResolvedValueOnce(emptyTriage);
    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    fireEvent.click(await screen.findByTestId('onboarding-scan-after-btn'));
    await screen.findByTestId('onboarding-found-step');
    vi.mocked(invoke).mockResolvedValueOnce(s2Presets);
    fireEvent.change(screen.getByLabelText('Search by brand or model'), { target: { value: 'acmer s2' } });
    const matches = await screen.findAllByRole('button', { name: /ACMER S2/ });
    expect(matches).toHaveLength(3);
    expect(matches[0].textContent).toContain(s2Presets[2].name);
    expect(useOnboardingStore.getState().triage?.tier).toBe('no_device_detected');
    const search = screen.getByLabelText('Search by brand or model');
    fireEvent.change(search, { target: { value: 'ACMER S2 Pro 48W' } });
    expect(screen.getAllByRole('button', { name: /ACMER S2/ })).toHaveLength(1);
    expect(screen.getByText(s2Presets[1].name)).toBeTruthy();
    fireEvent.change(search, { target: { value: 'S2' } });
    const byModel = screen.getAllByRole('button', { name: /ACMER S2/ });
    expect(byModel[0].textContent).toContain(s2Presets[2].name);
    expect(setup).not.toHaveBeenCalled();
    fireEvent.click(byModel[0]);
    expect(setup).toHaveBeenCalledExactlyOnceWith({ kind: 'preset', ...s2Presets[2], galvo: false });
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('offers only the requested RAY5 wattage after continuing without a serial probe', async () => {
    const setup = vi.fn();
    const diff = { ...serialDiffTriage.diff, serial_ports: [{ port_name: 'COM1' }, { port_name: 'COM5' }] };
    useOnboardingStore.setState({ step: 'found', triage: { ...serialDiffTriage, diff }, rawDiff: diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={setup} />);
    fireEvent.click(screen.getByRole('button', { name: 'Skip identification' }));
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    const presets = [5, 10, 20, 40].map(watts => ({
      id: `longer_ray5_${watts}w`, name: `Longer RAY5 ${watts}W`,
    }));
    vi.mocked(invoke).mockResolvedValueOnce(presets);
    const input = screen.getByTestId('onboarding-model-input');
    fireEvent.change(input, { target: { value: 'Longer Ray 5 10 watt' } });
    const matches = await screen.findAllByRole('button', { name: /Longer RAY5/ });
    expect(matches).toHaveLength(1);
    expect(matches[0].textContent).toContain('Longer RAY5 10W');
    expect(setup).not.toHaveBeenCalled();
    fireEvent.click(matches[0]);
    expect(setup).toHaveBeenCalledExactlyOnceWith({ kind: 'preset', ...presets[1], galvo: false });
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('offers the base model before Pro variants on a missing preset report and its review', async () => {
    const setup = vi.fn();
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={setup} />);
    fireEvent.click(screen.getByText('Report a laser without a scan'));
    vi.mocked(invoke).mockResolvedValueOnce(s2Presets);
    fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'acmer s2' } });
    const matches = await screen.findAllByRole('button', { name: /ACMER S2/ });
    expect(matches[0].textContent).toContain(s2Presets[2].name);
    fireEvent.click(screen.getByRole('combobox', { name: 'What happened? (optional)' }));
    fireEvent.click(screen.getByRole('option', { name: 'My laser is not listed' }));
    vi.mocked(invoke).mockResolvedValueOnce(s2Presets);
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    const review = within(await screen.findByTestId('onboarding-review-step'));
    const base = await review.findByRole('button', { name: /ACMER S2 \(4W/ });
    expect(setup).not.toHaveBeenCalled();
    fireEvent.click(base);
    expect(setup).toHaveBeenCalledExactlyOnceWith({ kind: 'preset', ...s2Presets[2], galvo: false });
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('keeps preset matches and scan retry on review after typing and clearing optional machine details', async () => {
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={vi.fn()} />);
    fireEvent.click(screen.getByText('Report a laser without a scan'));
    vi.mocked(invoke).mockResolvedValueOnce(s2Presets);
    fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'acmer s2' } });
    await screen.findAllByRole('button', { name: /ACMER S2/ });
    fireEvent.click(screen.getByRole('combobox', { name: 'What happened? (optional)' }));
    fireEvent.click(screen.getByRole('option', { name: 'My laser is not listed' }));

    fireEvent.click(screen.getByText('Machine details (optional)'));
    const ports = screen.getByLabelText(/Input and output ports/);
    fireEvent.change(ports, { target: { value: 'IN8 door' } });
    fireEvent.change(ports, { target: { value: '   ' } });

    vi.mocked(invoke).mockResolvedValueOnce(s2Presets);
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    const review = within(await screen.findByTestId('onboarding-review-step'));
    expect(await review.findByRole('button', { name: /ACMER S2 \(4W/ })).toBeTruthy();
    expect(review.getByRole('button', { name: 'Find your laser' })).toBeTruthy();

    // Non-empty optional details still hide the retry path so actual evidence is not discarded.
    fireEvent.click(review.getByRole('button', { name: 'Back' }));
    fireEvent.change(screen.getByLabelText(/Input and output ports/), { target: { value: 'IN8 door' } });
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    const keptReview = within(await screen.findByTestId('onboarding-review-step'));
    expect(keptReview.queryByRole('button', { name: 'Find your laser' })).toBeNull();
  });

  it('drops the old scan outcome if a new scan is abandoned', () => {
    const store = useOnboardingStore.getState();
    useOnboardingStore.setState({ step: 'found', triage: emptyTriage });
    store.manualReport();
    expect(useOnboardingStore.getState().scanOutcome).toBe('no_device_detected');
    store.retryScan();
    store.manualReport();
    expect(useOnboardingStore.getState().scanOutcome).toBeUndefined();
    expect(useOnboardingStore.getState().emptyScan).toBeUndefined();
  });

  it.each([true, false])('reviews only optional counts from an empty comparison (share %s)', async share => {
    const empty_scan = { usb_before: 5, usb_after: 5, serial_before: 3, serial_after: 2, usb_serial_after: 1, ignored: 'private' };
    const diff = { ...emptyTriage.diff, empty_scan };
    useOnboardingStore.setState({ step: 'found', triage: { ...emptyTriage, diff }, rawDiff: diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByText(/Report scan result/));
    fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: '80 w' } });
    expect(screen.getByRole('status').textContent).toContain('Add the model number');
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    const toggle = await screen.findByTestId('review-share-counts');
    expect(toggle.parentElement?.textContent).toContain('5 → 5');
    if (!share) {
      fireEvent.click(toggle);
      fireEvent.click(screen.getByRole('button', { name: 'Back' }));
      fireEvent.click(await screen.findByTestId('onboarding-review-send-btn'));
      expect((await screen.findByTestId('review-share-counts') as HTMLInputElement).checked).toBe(false);
    }
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await screen.findByTestId('onboarding-sent-step');
    const { description } = vi.mocked(feedbackService.submitReport).mock.calls[0][0];
    const packet = JSON.parse(description!);
    expect(packet.scan).toBe('no_device_detected');
    expect(packet.emptyScan).toEqual(share ? {
      usbBefore: 5, usbAfter: 5, serialBefore: 3, serialAfter: 2, usbSerialAfter: 1,
    } : undefined);
    expect(description).not.toContain('private');
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
  });

  it.each(['manual', 'no_device_detected', 'scan_failed', 'none_selected'])(
    'distinguishes %s without including an excluded device or a raw error', async scan => {
      render(<LaserOnboardingDialog onClose={vi.fn()} />);
      if (scan === 'scan_failed') {
        vi.mocked(onboardingService.captureBaseline).mockRejectedValueOnce(new Error('private port'));
        fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
        await screen.findByTestId('onboarding-error');
      } else if (scan !== 'manual') {
        vi.mocked(onboardingService.captureAttached).mockResolvedValueOnce(emptyTriage);
        fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
        fireEvent.click(await screen.findByTestId('onboarding-scan-after-btn'));
        await screen.findByTestId('onboarding-found-step');
        if (scan === 'none_selected') act(() => useOnboardingStore.setState({
          excludedItemKeys: ['serial:private port'], rawDiff: serialDiffTriage.diff,
        }));
      }
      fireEvent.click(screen.getByText(/Report (scan result|a laser without a scan)/));
      fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'AlgoLaser MK3 15W' } });
      fireEvent.click(screen.getByTestId('onboarding-willing-to-test'));
      fireEvent.click(screen.getByRole('combobox', { name: 'What happened? (optional)' }));
      fireEvent.click(screen.getByRole('option', { name: 'Laser not detected' }));
      fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
      fireEvent.click(await screen.findByTestId('onboarding-submit-btn'));
      await screen.findByTestId('onboarding-sent-step');
      const input = vi.mocked(feedbackService.submitReport).mock.calls[0][0];
      expect(JSON.parse(input.description!)).toMatchObject({ scan, problem: 'not_found' });
      expect(JSON.parse(input.description!).emptyScan).toBeUndefined();
      expect(input.reply_to_email).toBeNull();
      expect(input.notes).toContain('Willing to test');
      expect(JSON.stringify(input)).not.toContain('private port');
      expect(useOnboardingStore.getState().rawDiff).toBeNull();
      expect(onboardingService.clearSession).toHaveBeenCalled();
      expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
    });

  it.each([['jcz_lmc', 'galvo'], ['bsl', 'galvo'], ['lihuiyu_m2_nano', 'gantry'], ['grbl', 'unknown']] as const)(
    'keeps the CO2 source independent of motion for %s', async (adapter, motion) => {
      useOnboardingStore.setState({ step: 'dossier', triage: {
        ...unknownUsbTriage, tier: 'known_protocol', matched_adapter: adapter,
      } });
      render(<LaserOnboardingDialog onClose={vi.fn()} />);
      fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'Bench 40W' } });
      fireEvent.change(screen.getByTestId('onboarding-sources-input'), { target: { value: 'CO2' } });
      fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
      fireEvent.click(await screen.findByTestId('onboarding-submit-btn'));
      await screen.findByTestId('onboarding-sent-step');
      expect(onboardingService.stageDossier).toHaveBeenCalledWith(expect.objectContaining({
        laser_sources: 'CO2', motion_kind: motion,
      }));
      const report = vi.mocked(feedbackService.submitReport).mock.calls[0][0];
      expect(report.notes).toContain('Sources: CO2');
      expect(report.notes).toContain('Motion: ' + motion);
      expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    });

  it('can leave an unidentified JCZ report for the matching S9 preset without applying it', async () => {
    const setup = vi.fn();
    vi.mocked(onboardingService.stageJczReview).mockResolvedValueOnce(null);
    await useOnboardingStore.getState().startReview({
      ...useOnboardingStore.getState().dossier, motion_kind: 'galvo',
    }, null, '');
    vi.mocked(invoke).mockResolvedValueOnce([{ name: 'Sculpfun S9 (5.5W)', id: 'sculpfun_s9' }]);
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={setup} />);
    fireEvent.change(screen.getByLabelText('Brand and model'), { target: { value: 'sculpfun s9' } });
    await screen.findByText(/These presets are for moving heads/);
    expect(useOnboardingStore.getState().dossier.motion_kind).toBe('unknown');
    expect(setup).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: /Sculpfun S9/ }));
    expect(setup).toHaveBeenCalledExactlyOnceWith({
      kind: 'preset', name: 'Sculpfun S9 (5.5W)', id: 'sculpfun_s9', galvo: false,
    });
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('reads an idle Artisan only on request and never offers a live setup from that reading', async () => {
    vi.mocked(onboardingService.captureAttached).mockResolvedValue(serialDiffTriage);
    vi.mocked(onboardingService.artisanStatus).mockResolvedValueOnce({
      watts: 40, locked: true, emergency_triggered: true, safety_state: 1,
    }).mockResolvedValueOnce(null);
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    fireEvent.click(await screen.findByTestId('onboarding-scan-after-btn'));
    fireEvent.click(await screen.findByRole('checkbox', { name: /idle Snapmaker Artisan/ }));
    expect(onboardingService.artisanStatus).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    expect(await screen.findByText(/Emergency button Triggered/)).toBeTruthy();
    expect(screen.getByText(/40 W/)).toBeTruthy();
    expect(onboardingService.artisanStatus).toHaveBeenCalledWith('COM5');
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    expect(screen.queryByTestId('onboarding-setup-known-btn')).toBeNull();
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    expect(await screen.findByText(/Could not confirm an Artisan/)).toBeTruthy();
    expect(screen.queryByText(/Emergency button Triggered/)).toBeNull();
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
    expect(screen.getByTestId('onboarding-skip-probe-btn').textContent).toBe('Continue');
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    await screen.findByTestId('onboarding-setup-known-btn');
    expect(onboardingService.runSafeProbe).toHaveBeenCalledTimes(2);
  });

  it('offers to allow USB access when Linux refused the port', async () => {
    const allow = vi.spyOn(machineService, 'allowUsbAccess').mockResolvedValue();
    useOnboardingStore.setState({ step: 'found', triage: serialDiffTriage, rawDiff: serialDiffTriage.diff });
    vi.mocked(onboardingService.runSafeProbe).mockResolvedValueOnce({
      ...serialDiffTriage, summary_code: 'onboarding.triage.serial_unavailable',
      probe_transcript: [{
        baud: 115200, sent: '?', reply_hex: '', outcome: 'open_failed',
        reply_printable: '[usb_access_refused] access denied opening /dev/ttyUSB0: Permission denied',
      }],
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-ask-laser-btn'));
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Linux did not let Beam Bench use the laser');
    // Nothing else is using the port, so it must not say so.
    expect(alert.textContent).not.toContain('Another application');
    fireEvent.click(screen.getByRole('button', { name: 'Allow USB access' }));
    expect(allow).toHaveBeenCalledOnce();
    allow.mockRestore();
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

  it('returns to the unplugged scan without probing an unchanged port', async () => {
    vi.mocked(onboardingService.captureAttached).mockResolvedValueOnce(emptyTriage);
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    fireEvent.click(await screen.findByTestId('onboarding-scan-after-btn'));
    fireEvent.click(await screen.findByTestId('onboarding-restart-usb'));
    fireEvent.click(await screen.findByTestId('onboarding-scan-before-btn'));
    await screen.findByTestId('onboarding-scan-after-btn');
    expect(onboardingService.captureBaseline).toHaveBeenCalledTimes(2);
    expect(onboardingService.captureAttached).toHaveBeenCalledTimes(1);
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

  it('keeps discovery and the local address out of basic network reports', () => {
    useOnboardingStore.setState({ step: 'dossier', networkOnly: true, advancedCapture: false });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.queryByText('Find lasers on this network')).toBeNull();
    expect(screen.queryByLabelText(/Local only · private IPv4/)).toBeNull();
    fireEvent.click(screen.getByLabelText('Advanced protocol capture'));
    expect(screen.getByText('Find lasers on this network')).toBeTruthy();
    expect(screen.getByLabelText(/Local only · private IPv4/)).toBeTruthy();
    expect(invoke).not.toHaveBeenCalledWith('onboarding_network_lasers');
  });

  it('uses a discovered address only in the local recorder for a requested capture', async () => {
    useOnboardingStore.setState({ step: 'dossier', networkOnly: true, advancedCapture: false,
      evidence: { request: 'request', transport: 'network' } });
    vi.mocked(invoke).mockResolvedValueOnce(['192.168.1.2']).mockResolvedValueOnce({
      count: 1, bytes: 0, elapsed: 12000, inbound: 0, samples: [{ ms: 12, length: 0, endpoint: 1 }],
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Find lasers on this network' }));
    fireEvent.click(await screen.findByRole('button', { name: '192.168.1.2' }));
    const input = screen.getByLabelText(/Local only · private IPv4/) as HTMLInputElement;
    expect(input.value).toBe('192.168.1.2:');
    fireEvent.change(input, { target: { value: '192.168.1.2:88,99' } });
    fireEvent.click(screen.getByRole('button', { name: /Record locally/ }));
    await waitFor(() => expect(useOnboardingStore.getState().evidence.idle?.source).toBe('network'));
    expect(invoke).toHaveBeenCalledWith('onboarding_observe', {
      mode: 'network', target: '192.168.1.2:88,99', seconds: 12,
    });
    expect(JSON.stringify(useOnboardingStore.getState().evidence)).not.toContain('192.168.1.2');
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

  it.each([false, true])('prefers a matching macOS callout path and waits for consent (override %s)', async override => {
    const callout = '/dev/cu.usbserial-110';
    const dialin = '/dev/tty.usbserial-110';
    const serial_ports = [dialin, callout].map(port_name => ({ ...serialDiffTriage.diff.serial_ports[0], port_name }));
    const diff = { ...serialDiffTriage.diff, serial_ports };
    useOnboardingStore.setState({ step: 'found', triage: { ...serialDiffTriage, diff }, rawDiff: diff });
    vi.mocked(onboardingService.runSafeProbe).mockResolvedValueOnce(emptyTriage);
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(selectedOptionLabel('Select a port')).toBe(callout);
    if (override) await chooseOption('Select a port', dialin);
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Ask the laser' }));
    await screen.findByTestId('onboarding-rescan-btn');
    expect(onboardingService.runSafeProbe).toHaveBeenCalledExactlyOnceWith(override ? dialin : callout);
  });

  it('offers identification again after skipping, without a probe or losing the report', async () => {
    useOnboardingStore.setState({ step: 'found', triage: serialDiffTriage, rawDiff: serialDiffTriage.diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-skip-probe-btn'));
    const model = screen.getByTestId('onboarding-model-input');
    fireEvent.change(model, { target: { value: 'PCI Serial' } });
    expect(screen.getByRole('status').textContent).toContain('Add the model number');
    fireEvent.change(model, { target: { value: 'Z6' } });
    fireEvent.change(screen.getByLabelText('Notes'), { target: { value: 'USB connection' } });
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    fireEvent.click(await screen.findByTestId('review-identify-controller'));
    expect((screen.getByTestId('onboarding-ask-laser-btn') as HTMLButtonElement).disabled).toBe(false);
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('onboarding-skip-probe-btn'));
    expect((screen.getByTestId('onboarding-model-input') as HTMLInputElement).value).toBe('Z6');
    expect((screen.getByLabelText('Notes') as HTMLTextAreaElement).value).toBe('USB connection');
  });

  it('requires a manual choice for a lone generic macOS port before a probe', async () => {
    const port_name = '/dev/cu.BLTH';
    const diff = { ...serialDiffTriage.diff, serial_ports: [{ port_name, description: 'PCI Serial' }] };
    useOnboardingStore.setState({ step: 'found', triage: { ...serialDiffTriage, diff }, rawDiff: diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    const ask = screen.getByTestId('onboarding-ask-laser-btn') as HTMLButtonElement;
    expect(ask.disabled).toBe(true);
    await chooseOption('Select a port', port_name);
    expect(ask.disabled).toBe(false);
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
  });

  it('does not guess between distinct macOS ports with identical USB IDs', () => {
    const serial_ports = ['/dev/cu.usbserial-1', '/dev/tty.usbserial-1', '/dev/cu.usbserial-2']
      .map(port_name => ({ ...serialDiffTriage.diff.serial_ports[0], port_name }));
    const diff = { ...serialDiffTriage.diff, serial_ports };
    useOnboardingStore.setState({ step: 'found', triage: { ...serialDiffTriage, diff }, rawDiff: diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(selectedOptionLabel('Select a port')).toBe('Select a port');
    expect((screen.getByTestId('onboarding-ask-laser-btn') as HTMLButtonElement).disabled).toBe(true);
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
    if (!networkOnly) expect(onboardingService.rememberLaser).toHaveBeenLastCalledWith(serialDiffTriage.fingerprint, expect.anything(), true, undefined, 'RPT-1234');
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
    fireEvent.click(screen.getByLabelText('Advanced protocol capture'));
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
      expect(screen.queryByTestId('onboarding-simulate-btn')).toBeNull();
      fireEvent.click(screen.getByLabelText('Advanced protocol capture'));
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
    fireEvent.click(screen.getByLabelText('Advanced protocol capture'));
    fireEvent.click(screen.getByTestId('onboarding-simulate-btn'));
    expect(screen.getByText('Read status')).toBeTruthy();
    expect(screen.getByText(/Simulation only/)).toBeTruthy();
    expect(onboardingService.runSafeProbe).not.toHaveBeenCalled();
    expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
  });

  it('offers a recording follow-up after a fresh fingerprint match', () => {
    useOnboardingStore.setState({ step: 'found', triage: unknownUsbTriage, rawDiff: unknownUsbTriage.diff });
    render(<LaserOnboardingDialog onClose={vi.fn()} resumeLaser={remembered} news={{
      ...notice, new_steps: [], new_recording_requests: [{
        id: 'request', title_key: 'dialog.onboarding.read_status', instruction_key: 'instructions', max_seconds: 10,
      }],
    }} />);
    fireEvent.click(screen.getByRole('button', { name: 'Respond to request' }));
    expect(useOnboardingStore.getState().evidence.request).toBe('request');
    expect(useOnboardingStore.getState().evidence.limit).toBe(10);
    screen.getByTestId('laser-evidence');
    expect(screen.queryByTestId('onboarding-continue-dossier-btn')).toBeNull();
    expect(screen.queryByText('instructions')).toBeNull();
  });

  it('keeps a resumed galvo recording with the remembered laser it was for', () => {
    const fingerprint = {
      key: 'usb:04b4:1004', transport: 'raw_usb' as const, vendor_id: 0x04b4, product_id: 0x1004,
      generic_bridge: false, reply_signature: 'bsl1;board=ACMER;lcsparam.cfg=5:mopaPar;',
    };
    const board = {
      vendor_id: 0x04b4, product_id: 0x1004, device_class: 0, device_subclass: 0, device_protocol: 0,
      manufacturer: null, product: 'ACMER', serial_number: null, bus_id: '1', port_numbers: [1],
      interfaces: [], known_hint: 'bsl_unverified',
    };
    const diff = { ...unknownUsbTriage.diff, usb_devices: [board], serial_ports: [] };
    useOnboardingStore.setState({
      step: 'found', rawDiff: diff,
      triage: {
        ...unknownUsbTriage, diff, tier: 'known_protocol', matched_adapter: 'bsl',
        fingerprint: { ...fingerprint, reply_signature: null },
      },
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} resumeLaser={{ ...remembered, fingerprint }} news={{
      ...notice, new_steps: [], new_recording_requests: [{
        id: 'request', title_key: 'dialog.onboarding.read_status', instruction_key: 'instructions', max_seconds: 10,
      }],
    }} />);
    fireEvent.click(screen.getByRole('button', { name: 'Respond to request' }));
    expect(useOnboardingStore.getState().fingerprintOverride).toEqual(fingerprint);
  });

  it('remembers a review with the laser it is about before the scan fingerprint', async () => {
    const fingerprint = { ...unknownUsbTriage.fingerprint!, reply_signature: 'bsl1;board=ACMER;a=5:b;' };
    useOnboardingStore.setState({ step: 'review', triage: unknownUsbTriage, fingerprintOverride: fingerprint });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await waitFor(() => expect(onboardingService.rememberLaser).toHaveBeenCalledWith(
      fingerprint, expect.anything(), true, undefined, 'RPT-1234'));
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

  it.each(['bsl_sea_laser', 'bsl_unverified'])('opens galvo setup for a galvo laser with a BSL board (%s)', (hint) => {
    const setup = vi.fn();
    const board = { ...unknownUsbTriage.diff.usb_devices[0], known_hint: hint };
    const diff = { ...unknownUsbTriage.diff, usb_devices: [board] };
    useOnboardingStore.setState({
      step: 'found', rawDiff: diff,
      triage: { ...unknownUsbTriage, diff, tier: 'known_protocol', matched_adapter: 'bsl' },
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} onSetupKnownController={setup}
      resumeLaser={remembered} news={notice} />);
    fireEvent.click(screen.getByTestId('onboarding-setup-known-btn'));
    expect(setup).toHaveBeenCalledExactlyOnceWith({ kind: 'bsl_setup' });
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

  it('hides advanced capture until requested', () => {
    useOnboardingStore.setState({step:'dossier', manual:true});
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.queryByText(/Compare a known action/)).toBeNull();
    fireEvent.click(screen.getByLabelText('Advanced protocol capture'));
    expect(screen.getByText(/Compare a known action/)).toBeTruthy();
  });

  it('previews optional diagnostics locally before separate consent', async () => {
    useOnboardingStore.setState({step:'review', triage:{ ...unknownUsbTriage, diff: {
      ...unknownUsbTriage.diff, usb_devices:unknownUsbTriage.diff.usb_devices.slice(0, 1),
    }}});
    vi.mocked(invoke).mockResolvedValueOnce({usb:{bcdDevice:42}});
    vi.mocked(feedbackService.submitDiscoveryReport).mockResolvedValue({report_id:'r-test'});
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByText('Preview optional device diagnostics'));
    await screen.findByText(/bcdDevice/);
    const opt = screen.getByLabelText(/Include these device diagnostics/) as HTMLInputElement;
    expect(opt.checked).toBe(false);
    expect(feedbackService.submitDiscoveryReport).not.toHaveBeenCalled();
    fireEvent.click(opt);
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await screen.findByTestId('onboarding-sent-step');
    expect(JSON.parse(vi.mocked(feedbackService.submitDiscoveryReport).mock.calls[0][1]).diagnostics.usb.bcdDevice).toBe(42);
  });

  it('keeps manual reports available when a laser has no USB identity', async () => {
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Report a laser without a scan' }));
    fireEvent.change(screen.getByTestId('onboarding-model-input'), { target: { value: 'Laser D' } });
    fireEvent.change(screen.getByLabelText('Firmware version'), { target: { value: 'V2' } });
    fireEvent.click(screen.getByTestId('onboarding-review-send-btn'));
    await screen.findByTestId('onboarding-review-step');
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await waitFor(() => expect(feedbackService.submitReport).toHaveBeenCalledTimes(1));
    const input = vi.mocked(feedbackService.submitReport).mock.calls[0][0];
    expect(JSON.parse(input.description!)).toMatchObject({ firmware: 'V2', scan: 'manual', verifiedSupport: false });
  });

  it('sends a candidate result and selected data together after approval', async () => {
    const request = 'bsl-passive-status-v1';
    const message = 'feff00148000aa05' + '00'.repeat(11) + 'af';
    const response = 'feff00288001aa05' + '00'.repeat(31) + 'af';
    const frames = [message, response, message, response].map((hex, index) => ({
      us: index * 1000, direction: index % 2 ? 'in' as const : 'out' as const, hex,
    }));
    const idle = { source: 'usbpcap' as const, share: [], trace: { count: 4, inbound: 2, bytes: 120, elapsed: 3, frames,
      samples: [], offlineCheck: { reader: 'bsl' as const, accepted: 2, states: { idle: 2 }, version: 'test' } } };
    useOnboardingStore.setState({ step: 'review', triage: unknownUsbTriage,
      evidence: { request, recordingId: request, build: '0.2.52', validation: 'statusMatches', idle,
        configuration: [{ kind: 'settings', fields: { widthMm: 192 }, unresolved: [] }] } });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('checkbox', { name: /reviewed the recording/ }));
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await waitFor(() => expect(onboardingService.rememberLaser).toHaveBeenCalledWith(
      unknownUsbTriage.fingerprint, expect.anything(), true, request, 'RPT-1234'));
    const report = vi.mocked(feedbackService.submitDiscoveryReport).mock.calls[0][0].description!;
    expect(report).toContain('statusMatches');
    expect(report).toContain('offlineCheck');
    expect(report).not.toContain('widthMm');
    expect(report).not.toContain(message);
  });

  it('uses generic settings and requires a second choice to include opaque bytes', async () => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', manual: true, evidence: { transport: 'file' } });
    vi.mocked(invoke).mockResolvedValueOnce([{ kind: 'settings', fields: { binaryCandidates: [
      { format:'cfg', sha256:'1234567890', bytes:4, privateBase64:'AQIDBA==' },
    ] }, unresolved: [] }]);
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('checkbox', { name: /Treat as an unknown/ }));
    fireEvent.click(screen.getByRole('button', { name: 'Choose folder and find settings' }));
    await screen.findByText(/settings records/);
    expect(invoke).toHaveBeenCalledWith('onboarding_settings', { suggest:false, unknown:true });
    act(() => useOnboardingStore.setState({ step:'review' }));
    const choice = screen.getByRole('checkbox', { name: /Include cfg file/ }) as HTMLInputElement;
    expect(choice.checked).toBe(false);
    const approve = screen.getByRole('checkbox', { name: /Save this private evidence/ }) as HTMLInputElement;
    fireEvent.click(approve);
    fireEvent.click(choice);
    expect(approve.checked).toBe(false);
  });

  it('exports owner details without a recording and clears approval when excluded', async () => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', manual: true, evidence: {} });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByText('Machine details (optional)'));
    fireEvent.change(screen.getByLabelText(/Input and output ports/), { target: { value: 'Example port' } });
    act(() => useOnboardingStore.setState({ step: 'review' }));
    const approve = screen.getByRole('checkbox', { name: /Save this private evidence/ });
    const include = screen.getByRole('checkbox', { name: /Machine details/ });
    fireEvent.click(approve);
    fireEvent.click(include);
    expect((approve as HTMLInputElement).checked).toBe(false);
    fireEvent.click(include);
    fireEvent.click(approve);
    vi.mocked(invoke).mockResolvedValueOnce(true);
    fireEvent.click(screen.getByRole('button', { name: /Save driver bundle/ }));
    await screen.findByText(/Saved locally/);
    expect(invoke).toHaveBeenCalledWith('onboarding_save_payload', {
      trace: expect.objectContaining({ ownerReported: { portAssignments: 'Example port' }, recordings: [] }),
    });
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('includes settings only in an approved private bundle and revokes consent on removal', async () => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', manual: true, evidence: { transport: 'file' } });
    vi.mocked(invoke).mockResolvedValueOnce([{ kind: 'settings', fields: { widthMm: 275 }, unresolved: [] }]);
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Choose folder and find settings' }));
    await screen.findByText(/settings records/);
    expect(invoke).toHaveBeenCalledWith('onboarding_settings', { suggest: false });
    act(() => useOnboardingStore.setState({ step: 'review' }));
    const approve = screen.getByRole('checkbox', { name: /Save this private evidence/ });
    fireEvent.click(approve);
    const settings = screen.getByRole('checkbox', { name: /Include extracted settings/ });
    fireEvent.click(settings);
    expect((approve as HTMLInputElement).checked).toBe(false);
    fireEvent.click(settings);
    fireEvent.click(approve);
    vi.mocked(invoke).mockResolvedValueOnce(true);
    fireEvent.click(screen.getByRole('button', { name: /Save driver bundle/ }));
    await screen.findByText(/Saved locally/);
    expect(JSON.stringify(vi.mocked(invoke).mock.calls[1])).toContain('widthMm');
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('keeps configuration discovery local to the current wizard session', async () => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', manual: true, evidence: {} });
    let finish!: (records: unknown[]) => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const pending = useOnboardingStore.getState().readSettings(false);
    await waitFor(() => expect(invoke).toHaveBeenCalled());
    useOnboardingStore.getState().reset();
    finish([{ kind: 'settings', fields: { widthMm: 275 }, unresolved: [] }]);
    expect(await pending).toBe(false);
    expect(useOnboardingStore.getState().evidence).toEqual({});
  });

  it('collects four separate passive observations without replacing idle or connection captures', async () => {
    const triage = { ...unknownUsbTriage, diff: { ...unknownUsbTriage.diff, usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1) } };
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', triage, evidence: {} });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByText(/Compare a known action/));
    for (let i = 0; i < 4; i++) {
      vi.mocked(invoke).mockResolvedValueOnce({ count: 1, inbound: 0, bytes: 1, elapsed: 0, samples: [],
        frames: [{ us: 0, direction: 'out', hex: i < 2 ? '00' : '01' }] });
      fireEvent.click(screen.getByRole('button', { name: 'Record this USB example' }));
      await waitFor(() => expect(useOnboardingStore.getState().evidence.trials).toHaveLength(i + 1));
    }
    expect(useOnboardingStore.getState().evidence.idle).toBeUndefined();
    expect(useOnboardingStore.getState().evidence.connect).toBeUndefined();
    screen.getByText(/1 of 1 new patterns/);
    expect(vi.mocked(invoke).mock.calls.every(([cmd]) => cmd === 'onboarding_passive_usb')).toBe(true);
    act(() => useOnboardingStore.setState({ step: 'review' }));
    screen.getByRole('checkbox', { name: /Include labeled comparison recordings/ });
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('compares two manufacturer log captures and can detach the comparison', async () => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', triage: { ...unknownUsbTriage, diff: {
      ...unknownUsbTriage.diff, usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1),
    } }, evidence: {} });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    for (const delay of [210, 370]) {
      vi.mocked(invoke).mockResolvedValueOnce({ count: 2, inbound: 1, elapsed: 1, bytes: 2, samples: [],
        markers: [{ label: 'version', us: -100, precisionUs: 1 }],
        frames: [{ direction: 'out', us: 0, hex: '00' }, { direction: 'in', us: delay, hex: '11' }] });
      fireEvent.click(await screen.findByRole('button', { name: delay === 210 ?
        'Record with app action matching' : 'Record a second connection for comparison' }));
      await waitFor(() => expect(invoke).toHaveBeenCalledWith('onboarding_passive_usb',
        expect.objectContaining({ full: true, correlate: true })));
    }
    await screen.findByText(/1 repeated matches/);
    fireEvent.click(screen.getByRole('button', { name: 'Remove second recording' }));
    expect(useOnboardingStore.getState().evidence.connect?.trace.repeat).toBeUndefined();
    expect(useOnboardingStore.getState().evidence.connect?.trace.frames?.[1].us).toBe(210);
  });

  it('scopes follow-up requests to this device and never initiates recording',async()=>{
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', triage: { ...unknownUsbTriage, diff: {
      ...unknownUsbTriage.diff, usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1),
    } }, evidence: {} });
    act(()=>useOnboardingStore.getState().updateDossier({brand_and_model:'Unit test'}));
    render(<LaserOnboardingDialog onClose={vi.fn()}/>);
    const input=screen.getByLabelText(/Load an offline follow-up/);
    const attach=(model:string)=>fireEvent.change(input,{target:{files:[{size:100,text:async()=>JSON.stringify({
      schema:'beam-bench-followup-v1',transport:'usb',model,areas:['speed','invalid']
    })}]}});
    attach('Other');
    await screen.findByText(/Check the model, connection type/);
    attach('Unit test');
    await screen.findByText(/Next suggested area · Speed/);
    expect(invoke).not.toHaveBeenCalled();
  });

  it('guides collection and finishes only the two-minute passive reader',async()=>{
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', triage: { ...unknownUsbTriage, diff: {
      ...unknownUsbTriage.diff, usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1),
    } }, evidence: {} });
    let done!:()=>void;
    vi.mocked(invoke).mockImplementationOnce(()=>new Promise(resolve=>{
      done=()=>resolve({count:1,inbound:0,bytes:1,elapsed:0,samples:[],frames:[{us:0,direction:'out',hex:'00'}]});
    })).mockResolvedValueOnce(true);
    render(<LaserOnboardingDialog onClose={vi.fn()}/>);
    screen.getByText(/Next suggested area · Idle traffic/);
    fireEvent.click(screen.getByText('Skip for now'));
    screen.getByText(/Next suggested area · Connection/);
    fireEvent.click(screen.getByText('Capture a session or compare saved projects'));
    fireEvent.click(screen.getByText('Record normal use for up to 2 minutes'));
    await waitFor(()=>expect(invoke).toHaveBeenCalledWith('onboarding_passive_usb',expect.objectContaining({seconds:120,full:true})));
    fireEvent.click(await screen.findByText('Stop recording and keep captured data'));
    expect(vi.mocked(invoke).mock.calls[1][0]).toBe('onboarding_finish_recording');
    done();
    await screen.findByText(/Session 1 · 1 requests/);
    expect(useOnboardingStore.getState().evidence.idle).toBeUndefined();
  });

  it('adds an independent passive session with optional app matching', async () => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', triage: { ...unknownUsbTriage, diff: {
      ...unknownUsbTriage.diff, usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1),
    } }, evidence: {} });
    vi.mocked(invoke).mockResolvedValueOnce({count:2,inbound:1,bytes:2,elapsed:1,samples:[],markers:[],
      frames:[{us:0,direction:'out',hex:'00'},{us:1000,direction:'in',hex:'01'}]});
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByText('Capture a session or compare saved projects'));
    fireEvent.click(screen.getByLabelText(/Match timestamped events/));
    fireEvent.click(screen.getByRole('button',{name:'Listen to USB for 30 seconds'}));
    await screen.findByText(/Session 1 · 1 requests/);
    expect(invoke).toHaveBeenCalledWith('onboarding_passive_usb',expect.objectContaining({seconds:30,full:true,correlate:true}));
    expect(useOnboardingStore.getState().evidence.idle).toBeUndefined();
    act(()=>useOnboardingStore.setState({step:'review'}));
    const sessions = screen.getByRole('checkbox', { name: /Include all 1 sessions/ }) as HTMLInputElement;
    expect(sessions.checked).toBe(true);
    expect(feedbackService.submitDiscoveryReport).not.toHaveBeenCalled();
    fireEvent.click(sessions);
    expect(screen.queryByTestId('onboarding-send-bundle')).toBeNull();
    expect(screen.queryByRole('checkbox', {name:/reviewed the recording/})).toBeNull();
  });

  it.each([
    ['macOS', 'MacIntel', 'Mozilla/5.0 (Mac OS X 14_0)'],
    ['Linux', 'Linux x86_64', 'Mozilla/5.0 (X11; Linux x86_64)'],
  ])('hides all Windows-only live USB recording buttons (including advanced panels) on %s', (_os, platform, userAgent) => {
    const originalPlatform = navigator.platform;
    const originalUserAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'platform', { value: platform, configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: userAgent, configurable: true });
    try {
      useOnboardingStore.setState({
        advancedCapture: true,
        step: 'dossier',
        triage: {
          ...unknownUsbTriage,
          diff: { ...unknownUsbTriage.diff, usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1) },
        },
        evidence: {},
      });
      render(<LaserOnboardingDialog onClose={vi.fn()} />);
      const notice = screen.getByTestId('usb-capture-windows-only');
      expect(notice.textContent).toMatch(/requires a Windows PC/i);
      for (const label of [
        'Record driver data',
        'Record',
        'Listen to USB for 30 seconds',
        'Record normal use for up to 2 minutes',
        'Record a settings series with app logs',
        'Record this USB example',
        'Record this example with app log matching',
      ]) {
        expect(screen.queryByRole('button', { name: label }), label).toBeNull();
      }
    } finally {
      Object.defineProperty(navigator, 'platform', { value: originalPlatform, configurable: true });
      Object.defineProperty(navigator, 'userAgent', { value: originalUserAgent, configurable: true });
    }
  });

  it('records an unknown USB device and saves full data only to a separate approved bundle', async () => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', triage: { ...unknownUsbTriage, diff: {
      ...unknownUsbTriage.diff, usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1),
    } }, evidence: {} });
    const hex = '00ff'.repeat(32);
    vi.mocked(invoke).mockResolvedValueOnce({ count: 2, inbound: 1, elapsed: 2, bytes: 66, samples: [],
      frames: [{ direction: 'out', us: 0, hex: '0011' }, { direction: 'in', us: 2000, hex }] });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Record driver data' }));
    await waitFor(() => expect(useOnboardingStore.getState().evidence.connect?.trace.frames).toHaveLength(2));
    expect(invoke).toHaveBeenCalledWith('onboarding_passive_usb', expect.objectContaining({ full: true }));
    act(() => useOnboardingStore.setState({ step: 'review' }));
    const save = screen.getByRole('button', { name: 'Save driver bundle' });
    fireEvent.click(save);
    expect(invoke).toHaveBeenCalledTimes(1);
    vi.mocked(invoke).mockResolvedValueOnce(true);
    fireEvent.click(screen.getByRole('checkbox', { name: /Save these complete/ }));
    fireEvent.click(save);
    await screen.findByText(/Saved locally/);
    expect(invoke).toHaveBeenCalledWith('onboarding_save_payload', expect.objectContaining({
      trace: expect.objectContaining({ recordings: [expect.objectContaining({ bytes: 66, inbound: 1 })] }),
    }));
    expect(JSON.stringify(vi.mocked(invoke).mock.calls[1])).toContain(hex);
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });

  it('sends only selected full recordings with explicit consent and retries without saving', async () => {
    const capture = (hex: string) => ({ source: 'usbpcap' as const, share: [0],
      trace: { count: 1, inbound: 1, bytes: 4, elapsed: 0,
        samples: [{ ms: 0, length: 4, endpoint: 130, preview: hex }],
        frames: [{ direction: 'in' as const, us: 0, hex }] } });
    useOnboardingStore.setState({ step: 'review', triage: unknownUsbTriage,
      evidence: { idle: capture('feedface'), connect: capture('deadcafe') } });
    const submit = vi.mocked(feedbackService.submitDiscoveryReport);
    submit.mockRejectedValueOnce(new Error('unconfirmed')).mockResolvedValueOnce({ report_id: 'r-test' });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(submit).not.toHaveBeenCalled();
    fireEvent.click(screen.getAllByRole('checkbox')[0]);
    const button = screen.getByTestId('onboarding-submit-btn');
    expect((button as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole('checkbox',{ name:/reviewed the recording/ }));
    fireEvent.click(button);
    await waitFor(() => expect(useOnboardingStore.getState().error).toContain('unconfirmed'));
    expect(useOnboardingStore.getState().step).toBe('review');
    fireEvent.click(button);
    await screen.findByTestId('onboarding-sent-step');
    expect(submit).toHaveBeenCalledTimes(2);
    const [input, raw, nonce] = submit.mock.calls[0];
    expect(submit.mock.calls[1]).toEqual([input, raw, nonce]);
    expect(nonce).toMatch(/^[a-f0-9]{64}$/);
    expect(JSON.parse(raw).recordings).toHaveLength(1);
    expect(raw).toContain('deadcafe');
    expect(raw).not.toContain('feedface');
    expect(input.description).not.toMatch(/feedface|deadcafe/);
    expect(useOnboardingStore.getState().sentWithBundle).toBe(true);
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
    expect(feedbackService.saveReport).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith('onboarding_save_payload', expect.anything());
  });

  it.each(['file', 'serial', 'network', 'bluetooth'] as const)('records local %s metadata without retaining the selector', async (mode) => {
    useOnboardingStore.setState({ advancedCapture: true, step: 'dossier', manual: true, evidence: { transport: mode } });
    vi.mocked(invoke).mockResolvedValueOnce({ count: 1, bytes: 0, elapsed: 12000, inbound: 0,
      samples: [{ ms: 12, length: 0, endpoint: 1 }] });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.change(screen.getByLabelText(/Local only/), { target: { value: 'private-selector' } });
    fireEvent.click(screen.getByRole('button', { name: /Record locally/ }));
    await waitFor(() => expect(useOnboardingStore.getState().evidence[mode === 'file' ? 'connect' : 'idle']?.source).toBe(mode));
    expect(invoke).toHaveBeenCalledWith('onboarding_observe', { mode, target: 'private-selector', seconds: 12 });
    expect(JSON.stringify(useOnboardingStore.getState().evidence)).not.toContain('private-selector');
  });

  it('requires explicit recording approval and drops the attachment on reset', async () => {
    const idle = { source: 'usbpcap' as const, share: [], trace: { count: 1, inbound: 1, elapsed: 0, bytes: 3,
      samples: [{ endpoint: 130, length: 3, ms: 0, preview: 'aabbcc' }] } };
    useOnboardingStore.setState({ step: 'review', triage: unknownUsbTriage, evidence: { idle } });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('checkbox', { name: /reviewed the recording/ }));
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await waitFor(() => expect(feedbackService.submitReport).toHaveBeenCalledTimes(1));
    expect(vi.mocked(feedbackService.submitReport).mock.calls[0][0].description).not.toContain('aabbcc');
    act(() => useOnboardingStore.getState().reset());
    expect(useOnboardingStore.getState().evidence).toEqual({});
  });

  it('clears device evidence after a change of hardware selection', async () => {
    useOnboardingStore.setState({ step: 'found', triage: unknownUsbTriage, rawDiff: unknownUsbTriage.diff,
      evidence: { previous: 'old-report', controller: 'old-controller' } });
    vi.mocked(onboardingService.setExcludedDevices).mockResolvedValueOnce(emptyTriage);
    await useOnboardingStore.getState().toggleItemIncluded('usb:1:3:1234:5678');
    expect(useOnboardingStore.getState().evidence).toEqual({});
  });

  it('preserves selected sample bytes only after review in a saved recording', async () => {
    const connect = { source: 'usbpcap' as const, share: [0], trace: { count: 2, inbound: 1, elapsed: 1, bytes: 4,
      samples: [{ endpoint: 6, length: 2, ms: 0, preview: '1234' }, { endpoint: 130, length: 2, ms: 1, preview: 'abcd' }] } };
    useOnboardingStore.setState({ step: 'review', triage: unknownUsbTriage, evidence: { connect } });
    vi.mocked(feedbackService.saveReport).mockResolvedValueOnce({ path: 'local.json', size_bytes: 12 });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('onboarding-save-file-btn'));
    expect(feedbackService.saveReport).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('checkbox', { name: /reviewed the recording/ }));
    fireEvent.click(screen.getByTestId('onboarding-save-file-btn'));
    await waitFor(() => expect(feedbackService.saveReport).toHaveBeenCalledTimes(1));
    const saved = vi.mocked(feedbackService.saveReport).mock.calls[0][0].description!;
    expect(saved).toContain('1234');
    expect(saved).not.toContain('abcd');
    expect(feedbackService.submitReport).not.toHaveBeenCalled();
  });
});

describe('Windows discovery enrollment',()=>{
  afterEach(()=>{cleanup();vi.mocked(invoke).mockReset();});
  const view=async(initial:string)=>{
    useOnboardingStore.setState({busy:false});
    vi.mocked(invoke).mockReset().mockResolvedValueOnce(initial);
    await act(async()=>{render(<DiscoverySetup vid={1204} pid={4100}/>);});
  };
  it.each(['driver','service'])('checks %s first and requires an explicit click',async state=>{
    await view(state);
    const button=await screen.findByRole('button',{name:'Enable Laser Discovery'});
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith('onboarding_enable_discovery',{vid:1204,pid:4100,enable:false});
    let resolve!:(v:string)=>void;
    vi.mocked(invoke).mockImplementationOnce(()=>new Promise<string>(r=>{resolve=r;}));
    fireEvent.click(button);
    expect(useOnboardingStore.getState().busy).toBe(true);
    expect(invoke).toHaveBeenLastCalledWith('onboarding_enable_discovery',{vid:1204,pid:4100,enable:true});
    await act(async()=>resolve(state==='driver'?'restart':'ready'));
    expect(useOnboardingStore.getState().busy).toBe(false);
    expect(screen.getByRole('status').textContent).toMatch(state==='driver'?/restart Windows/:/enabled for this device/);
    expect(invoke).toHaveBeenCalledTimes(2);
  });
  it('offers a device-specific reminder without starting a capture or reinstalling', async () => {
    useOnboardingStore.setState({advancedCapture:false});
    await view('driver');
    vi.mocked(invoke).mockResolvedValueOnce('restart');
    await act(async()=>fireEvent.click(screen.getByRole('button',{name:'Enable Laser Discovery'})));
    cleanup();
    render(<DiscoveryReminder vid={1204} pid={4101}/>);
    expect(screen.queryByText(/Continue USB setup/)).toBeNull();
    render(<DiscoveryReminder vid={1204} pid={4100}/>);
    fireEvent.click(screen.getByText(/Continue USB setup/));
    expect(useOnboardingStore.getState().advancedCapture).toBe(true);
    expect(invoke).toHaveBeenCalledTimes(2);
    useOnboardingStore.setState({advancedCapture:false});
    cleanup();
    render(<DiscoveryReminder vid={1204} pid={4100}/>);
    expect(screen.queryByText(/Continue USB setup/)).toBeNull();
  });
  it.each(['unsigned','different','previous','version','missing'])('does not overwrite %s',async state=>{
    await view(state);
    await screen.findByRole('button',{name:'Check again'});
    expect(screen.queryByText('Enable Laser Discovery')).toBeNull();
    expect(invoke).toHaveBeenCalledTimes(1);
  });
  it('updates a matching prior enrollment only on explicit request',async()=>{
    await view('update');
    expect(invoke).toHaveBeenCalledTimes(1);
    vi.mocked(invoke).mockResolvedValueOnce('ready');
    await act(async()=>{fireEvent.click(screen.getByText('Update Laser Discovery'));});
    expect(invoke).toHaveBeenLastCalledWith('onboarding_enable_discovery',{vid:1204,pid:4100,enable:true,update:true});
    expect(screen.getByRole('status').textContent).toMatch(/enabled for this device/);
  });
  it('allows retry after cancellation without capturing',async()=>{
    await view('service');
    vi.mocked(invoke).mockResolvedValueOnce('cancelled').mockResolvedValueOnce('ready');
    await act(async()=>{fireEvent.click(screen.getByText('Enable Laser Discovery'));});
    await act(async()=>{fireEvent.click(screen.getByText('Retry setup'));});
    await screen.findByText(/enabled for this device/);
    expect(vi.mocked(invoke).mock.calls.every(([cmd])=>cmd==='onboarding_enable_discovery')).toBe(true);
  });
});

it('filters only accessories for a single laser, with reversible camera keys and blind scan enabled', async () => {
  const { accessoryKeys } = await import('../../../stores/onboardingStore');
  const controller = unknownUsbTriage.diff.usb_devices[0];
  const hub = { ...controller, device_class: 9, port_numbers: [2] };
  const camera = { ...controller, device_class: 239, port_numbers: [4],
    interfaces: [{ number: 0, class: 14, subclass: 1, protocol: 0 }] };
  const accessory = { display_name: 'Video', backend_kind: 'uvc' };
  const diff = { ...unknownUsbTriage.diff, usb_devices: [hub, camera, controller],
    cameras: [accessory, accessory], network_interfaces: [], serial_ports: [] };
  const exclusions = accessoryKeys(diff);
  expect(exclusions).toEqual(['usb:1:2:1234:5678', 'usb:1:4:1234:5678', 'camera:uvc:Video:0', 'camera:uvc:Video:1']);
  expect(accessoryKeys({ ...diff, usb_devices: [...diff.usb_devices, controller] })).toEqual([]);
  expect(accessoryKeys({ ...diff, usb_devices: [hub, camera] })).toEqual([]);
  const store = useOnboardingStore;
  store.getState().reset();
  store.getState().updateEvidence({ unknown: true });
  vi.mocked(onboardingService.captureAttached).mockResolvedValueOnce({ ...unknownUsbTriage, diff });
  vi.mocked(onboardingService.setExcludedDevices).mockResolvedValueOnce({ ...unknownUsbTriage,
    diff: { ...diff, usb_devices: [controller], cameras: [] } });
  await store.getState().captureAttached();
  expect(onboardingService.captureAttached).toHaveBeenLastCalledWith(true);
  expect(onboardingService.setExcludedDevices).toHaveBeenLastCalledWith(exclusions);
  expect(store.getState().rawDiff?.usb_devices).toHaveLength(3);
  expect(store.getState().triage?.diff.usb_devices).toEqual([controller]);
  store.getState().reset();
});

describe('Send laser details from galvo setup', () => {
  const fingerprint: LaserFingerprint = {
    key: 'usb:04b4:1004', transport: 'raw_usb', vendor_id: 0x04b4, product_id: 0x1004,
    generic_bridge: false, reply_signature: 'bsl1;board=ACMER;lcsparam.cfg=5:mopaPar;',
  };
  const details: OnboardingDossierInput = {
    brand_and_model: 'ACMER PM', laser_sources: 'Fiber', motion_kind: 'galvo', workspace_mm: null,
    peripherals: {
      homing: false, autofocus: false, air_assist: false, door_interlock: false, camera: false, rotary: false,
    },
    manual_url: null, willing_to_test: false, notes: '',
  };
  function SendDetails() {
    const { openReview } = useOnboardingHost();
    return <button type="button" onClick={() => openReview(details, fingerprint)}>Send laser details</button>;
  }
  const open = async () => {
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Send laser details' })); });
  };

  beforeEach(() => {
    vi.clearAllMocks();
    useRemoteHostStore.setState({ enabled: false });
    vi.mocked(onboardingService.clearSession).mockResolvedValue(undefined);
    vi.mocked(onboardingService.stageGalvoReview).mockResolvedValue(undefined);
    vi.mocked(onboardingService.stageDossier).mockResolvedValue(undefined);
    vi.mocked(onboardingService.rememberLaser).mockResolvedValue({
      id: 'laser-1', brand_and_model: 'ACMER PM', fingerprint, first_seen: '2026-12-15',
      wave_done: 0, recordings_sent: [], steps_passed: [],
    });
    vi.mocked(feedbackService.submitReport).mockResolvedValue({ report_id: 'r-1' } as never);
    useOnboardingStore.getState().reset();
  });
  afterEach(() => { cleanup(); });

  it('startReview waits for a pending session clear', async () => {
    let cleared = () => {};
    vi.mocked(onboardingService.clearSession).mockReturnValueOnce(new Promise((resolve) => {
      cleared = () => resolve(undefined);
    }));
    useOnboardingStore.getState().reset();
    const started = useOnboardingStore.getState().startReview(details, fingerprint);
    await Promise.resolve();
    expect(onboardingService.stageGalvoReview).not.toHaveBeenCalled();
    cleared();
    await started;
    expect(onboardingService.stageGalvoReview).toHaveBeenCalledExactlyOnceWith(details);
    expect(useOnboardingStore.getState().step).toBe('review');
  });

  it('opening a galvo review never shows the scan step', async () => {
    let staged = () => {};
    vi.mocked(onboardingService.stageGalvoReview).mockReturnValueOnce(new Promise((resolve) => {
      staged = () => resolve(undefined);
    }));
    render(<OnboardingHost><SendDetails /></OnboardingHost>);
    await open();
    expect(screen.getByTestId('laser-onboarding-dialog')).toBeTruthy();
    expect(screen.queryByTestId('onboarding-scan-before-btn')).toBeNull();
    expect(screen.queryByTestId('onboarding-review-step')).toBeNull();
    await act(async () => { staged(); });
    expect(await screen.findByTestId('onboarding-review-step')).toBeTruthy();
    expect(screen.queryByText(/^1\. /)).toBeNull();
  });

  it('says galvo setup findings are included instead of scanned devices', async () => {
    render(<OnboardingHost><SendDetails /></OnboardingHost>);
    await open();
    await screen.findByTestId('onboarding-review-step');
    expect(screen.getByText('What galvo laser setup read from the laser is included.')).toBeTruthy();
    expect(screen.queryByText(/newly plugged device/)).toBeNull();
  });

  it('remembers the galvo laser it was opened for', async () => {
    render(<OnboardingHost><SendDetails /></OnboardingHost>);
    await open();
    fireEvent.click(await screen.findByTestId('onboarding-submit-btn'));
    await screen.findByTestId('onboarding-sent-step');
    await waitFor(() => expect(onboardingService.rememberLaser).toHaveBeenCalledExactlyOnceWith(
      fingerprint, details, true, undefined, 'r-1',
    ));
  });

  it('closing Review and sending again still works', async () => {
    render(<OnboardingHost><SendDetails /></OnboardingHost>);
    await open();
    await screen.findByTestId('onboarding-review-step');
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Close' })); });
    expect(screen.queryByTestId('laser-onboarding-dialog')).toBeNull();
    await open();
    expect(await screen.findByTestId('onboarding-review-step')).toBeTruthy();
    expect(onboardingService.stageGalvoReview).toHaveBeenCalledTimes(2);
  });

  it('editing optional details keeps the galvo record', async () => {
    render(<OnboardingHost><SendDetails /></OnboardingHost>);
    await open();
    await screen.findByTestId('onboarding-review-step');
    const clears = vi.mocked(onboardingService.clearSession).mock.calls.length;
    fireEvent.click(screen.getByRole('button', { name: 'Add optional controller and software details' }));
    expect(screen.queryByRole('button', { name: 'Back' })).toBeNull();
    await act(async () => { fireEvent.click(screen.getByTestId('onboarding-review-send-btn')); });
    expect(await screen.findByTestId('onboarding-review-step')).toBeTruthy();
    expect(onboardingService.stageDossier).toHaveBeenCalledOnce();
    expect(onboardingService.clearSession).toHaveBeenCalledTimes(clears);
    expect(screen.getByText('What galvo laser setup read from the laser is included.')).toBeTruthy();
  });

  it('opens JCZ review directly and remembers only the matched controller', async () => {
    const jcz = { ...fingerprint, key: 'usb:9588:9899', vendor_id: 0x9588, product_id: 0x9899 };
    vi.mocked(onboardingService.stageJczReview).mockResolvedValueOnce(jcz);
    await useOnboardingStore.getState().startReview({ ...details, brand_and_model: '' }, null, '1 / 3');
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.getByText('The report includes USB identification for your JCZ controller.')).toBeTruthy();
    expect(screen.queryByText(/What galvo laser setup read/)).toBeNull();
    expect(screen.getByText('Enter the brand and model of your laser.')).toBeTruthy();
    expect((screen.getByTestId('onboarding-submit-btn') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByLabelText('Brand and model'), { target: { value: 'My JCZ' } });
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await waitFor(() => expect(onboardingService.rememberLaser).toHaveBeenCalledWith(jcz, expect.objectContaining({brand_and_model:'My JCZ'}), true, undefined, 'r-1'));
    expect(onboardingService.stageGalvoReview).not.toHaveBeenCalled();
  });

  it('keeps CO2 and the identified galvo together when adding a problem to a JCZ report', async () => {
    const board = { ...fingerprint, key: 'usb:9588:9899', vendor_id: 0x9588, product_id: 0x9899 };
    vi.mocked(onboardingService.stageJczReview).mockResolvedValueOnce(board);
    await useOnboardingStore.getState().startReview({
      ...details, brand_and_model: 'CO2 marker', laser_sources: 'CO2',
    }, null, '1 / 3');
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('combobox', { name: 'What happened? (optional)' }));
    fireEvent.click(screen.getByRole('option', { name: 'Connection failed' }));
    expect(screen.queryByRole('button', { name: 'Find your laser' })).toBeNull();
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await screen.findByTestId('onboarding-sent-step');
    const report = vi.mocked(feedbackService.submitReport).mock.calls[0][0];
    expect(report.notes).toContain('Sources: CO2');
    expect(report.notes).toContain('Motion: galvo');
    expect(JSON.parse(report.description!)).toMatchObject({ setup: 'jcz', problem: 'connection' });
    expect(onboardingService.rememberLaser).toHaveBeenCalledWith(board, expect.objectContaining({ laser_sources: 'CO2' }), true, undefined, 'r-1');
  });

  it('describes a JCZ report without a unique USB match and skips remembering it', async () => {
    vi.mocked(onboardingService.stageJczReview).mockResolvedValueOnce(null);
    await useOnboardingStore.getState().startReview(details, null, '');
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.getByText('The report includes your laser details without USB identification.')).toBeTruthy();
    expect(screen.queryByText(/What galvo laser setup read/)).toBeNull();
    fireEvent.click(screen.getByTestId('onboarding-submit-btn'));
    await screen.findByTestId('onboarding-sent-step');
    expect(onboardingService.rememberLaser).not.toHaveBeenCalled();
  });

  it('shows only the error when galvo setup has nothing to send', async () => {
    vi.mocked(onboardingService.stageGalvoReview).mockRejectedValueOnce('Run galvo laser setup first.');
    render(<OnboardingHost><SendDetails /></OnboardingHost>);
    await open();
    expect((await screen.findByTestId('onboarding-error')).textContent).toContain('Run galvo laser setup first.');
    expect(screen.queryByTestId('onboarding-review-step')).toBeNull();
    expect(screen.queryByTestId('onboarding-scan-before-btn')).toBeNull();
  });

  it('lets an unidentified BSL review switch to a matching moving-head preset or retry Find your laser', async () => {
    const setup = vi.fn();
    function SendUnidentifiedBsl() {
      const { openReview } = useOnboardingHost();
      return (
        <button
          type="button"
          onClick={() => openReview({ ...details, brand_and_model: 'acmer s2', motion_kind: 'unknown' }, null, 'rec-bsl-none', setup)}
        >
          Send unidentified BSL
        </button>
      );
    }
    vi.mocked(invoke).mockResolvedValueOnce([
      { id: 'acmer_s2_pro_36w', name: 'ACMER S2 Pro 36W' },
      { id: 'acmer_s2', name: 'ACMER S2 (4W / 7W / 12W / 20W)' },
    ]);
    render(<OnboardingHost><SendUnidentifiedBsl /></OnboardingHost>);
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Send unidentified BSL' })); });
    const review = within(await screen.findByTestId('onboarding-review-step'));
    await review.findByText(/These presets are for moving heads/);
    const presetButton = await review.findByRole('button', { name: /ACMER S2 \(4W/ });
    const scanButton = review.getByRole('button', { name: 'Find your laser' });
    fireEvent.click(presetButton);
    expect(setup).toHaveBeenCalledExactlyOnceWith({
      kind: 'preset',
      id: 'acmer_s2',
      name: 'ACMER S2 (4W / 7W / 12W / 20W)',
      galvo: false,
    });
    expect(feedbackService.submitReport).not.toHaveBeenCalled();

    // Reopen and verify Find your laser returns to the scan step (and identified BSL reviews do not offer it).
    expect(scanButton).toBeTruthy();
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Send unidentified BSL' })); });
    const reviewAgain = within(await screen.findByTestId('onboarding-review-step'));
    fireEvent.click(reviewAgain.getByRole('button', { name: 'Find your laser' }));
    expect(await screen.findByTestId('onboarding-scan-step')).toBeTruthy();
  });

  it.each([false, true])('rechecks BSL motion after a gantry rescan unless explicitly edited (edited=%s)', async (edited) => {
    const store = useOnboardingStore.getState();
    // A USB path or failed handshake can imply galvo motion without a fingerprint.
    await store.startReview(details, null, undefined, 'failed-handshake');
    if (edited) store.updateDossier({ motion_kind: 'galvo' });
    store.retryScan();
    expect(useOnboardingStore.getState().step).toBe('scan');
    vi.mocked(onboardingService.captureBaseline).mockResolvedValueOnce(0);
    vi.mocked(onboardingService.captureAttached).mockResolvedValueOnce({
      ...emptyTriage, tier: 'known_protocol', matched_adapter: 'lihuiyu_m2_nano',
    });
    await store.captureBaseline();
    await store.captureAttached();
    await store.stageAndReview();
    expect(onboardingService.stageDossier).toHaveBeenCalledWith(expect.objectContaining({
      brand_and_model: details.brand_and_model, motion_kind: edited ? 'galvo' : 'gantry',
    }));
  });

  it('does not offer Find your laser on an identified BSL galvo review', async () => {
    render(<OnboardingHost><SendDetails /></OnboardingHost>);
    await open();
    const review = within(await screen.findByTestId('onboarding-review-step'));
    expect(review.queryByRole('button', { name: 'Find your laser' })).toBeNull();
  });

  it('hides Windows-only USBPcap recording buttons during serial-mode onboarding on Linux', () => {
    const originalPlatform = navigator.platform;
    const originalUserAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'platform', { value: 'Linux x86_64', configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: 'Mozilla/5.0 (X11; Linux x86_64)', configurable: true });
    try {
      useOnboardingStore.setState({
        step: 'dossier',
        advancedCapture: true,
        triage: {
          ...serialDiffTriage,
          diff: {
            ...serialDiffTriage.diff,
            usb_devices: unknownUsbTriage.diff.usb_devices.slice(0, 1),
          },
        },
        evidence: { transport: 'serial' },
      });
      render(<LaserOnboardingDialog onClose={vi.fn()} />);
      expect(screen.getByTestId('usb-capture-windows-only')).toBeTruthy();
      for (const label of [
        'Record driver data',
        'Record',
        'Listen to USB for 30 seconds',
        'Record normal use for up to 2 minutes',
        'Record a settings series with app logs',
        'Record this USB example',
        'Record this example with app log matching',
      ]) {
        expect(screen.queryByRole('button', { name: label }), label).toBeNull();
      }
    } finally {
      Object.defineProperty(navigator, 'platform', { value: originalPlatform, configurable: true });
      Object.defineProperty(navigator, 'userAgent', { value: originalUserAgent, configurable: true });
    }
  });
});
