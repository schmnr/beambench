import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '../../../services/invoke';
import { onboardingService } from '../../../services/onboardingService';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { OnboardingTriageResult } from '../../../types/onboarding';
import { LaserOnboardingDialog } from '../LaserOnboardingDialog';

vi.mock('../../../services/invoke', () => ({
  invoke: vi.fn(),
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));
vi.mock('../../../services/onboardingService', () => ({
  onboardingService: {
    captureBaseline: vi.fn().mockResolvedValue(1),
    captureAttached: vi.fn(),
    setExcludedDevices: vi.fn(),
    clearSession: vi.fn().mockResolvedValue(undefined),
    stageDossier: vi.fn().mockResolvedValue(undefined),
    refreshLaserCatalog: vi.fn().mockResolvedValue({ status: 'unchanged' }),
  },
}));

const bslSingleUsbTriage: OnboardingTriageResult = {
  tier: 'known_protocol',
  summary_code: 'onboarding.triage.known_protocol',
  matched_adapter: 'bsl',
  diff: {
    usb_devices: [
      {
        vendor_id: 0x04b4,
        product_id: 0x1004,
        device_class: 0,
        device_subclass: 0,
        device_protocol: 0,
        manufacturer: 'SEATHINKING',
        product: 'SEA-LASER',
        interfaces: [],
        bus_id: 'bus-1',
        port_numbers: [1],
      },
    ],
    serial_ports: [],
    cameras: [],
    network_interfaces: [],
    unchanged_count: 0,
  },
  fingerprint: {
    key: 'usb:04b4:1004',
    transport: 'raw_usb',
    vendor_id: 0x04b4,
    product_id: 0x1004,
    generic_bridge: false,
  },
  probe_transcript: [],
};

describe('GalvoCaptureChecklist and two-mode onboarding', () => {
  const originalPlatform = navigator.platform;
  const originalUserAgent = navigator.userAgent;

  beforeEach(() => {
    useOnboardingStore.getState().reset();
    useRemoteHostStore.setState({ enabled: false });
    vi.mocked(invoke).mockReset();
    Object.defineProperty(navigator, 'platform', { value: 'Win32', configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: 'Windows NT 10.0', configurable: true });
  });

  afterEach(() => {
    cleanup();
    useOnboardingStore.getState().reset();
    Object.defineProperty(navigator, 'platform', { value: originalPlatform, configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: originalUserAgent, configurable: true });
  });

  it('shows the full five-step galvo checklist without requiring advancedCapture and distinguishes recorded traffic from verified support', async () => {
    useOnboardingStore.setState({
      step: 'dossier',
      advancedCapture: false,
      triage: bslSingleUsbTriage,
      dossier: {
        ...useOnboardingStore.getState().dossier,
        brand_and_model: 'ACMER PM 30W',
        motion_kind: 'galvo',
      },
      evidence: {},
    });

    vi.mocked(invoke).mockResolvedValueOnce({
      count: 4,
      inbound: 2,
      elapsed: 1200,
      bytes: 128,
      samples: [],
      frames: [
        { direction: 'out', us: 0, endpoint: 0x06, hex: '01010000' },
        { direction: 'in', us: 1000, endpoint: 0x88, hex: '01012000' },
      ],
    });

    render(<LaserOnboardingDialog onClose={vi.fn()} />);

    expect(screen.getByTestId('galvo-full-checklist')).toBeTruthy();
    expect(screen.getByTestId('checklist-step-1')).toBeTruthy();
    expect(screen.getByTestId('checklist-step-2').textContent).toMatch(/never attached automatically/i);
    expect(screen.getByTestId('checklist-step-3')).toBeTruthy();
    expect(screen.getByTestId('checklist-step-4').textContent).toMatch(
      /already know work safely with your laser and manufacturer software/i,
    );
    expect(screen.getByTestId('checklist-step-5')).toBeTruthy();
    expect(screen.getByTestId('checklist-traffic-vs-verified').textContent).toMatch(
      /does not mean Beam Bench has verified hardware support/i,
    );

    // Step 5 lists only ticked accessories dynamically.
    expect(screen.queryByTestId('checklist-accessory-row-work_light')).toBeNull();
    fireEvent.click(screen.getByTestId('checklist-accessory-toggle-work_light'));
    expect(screen.getByTestId('checklist-accessory-row-work_light')).toBeTruthy();

    // Recording Step 1 captures duplex traffic and marks USB traffic recorded.
    fireEvent.click(screen.getByTestId('checklist-record-connect-btn'));
    await waitFor(() =>
      expect(screen.getByTestId('checklist-step-1-counts').textContent).toMatch(/USB traffic recorded/i),
    );
    expect(invoke).toHaveBeenCalledWith(
      'onboarding_passive_usb',
      expect.objectContaining({ vid: 0x04b4, pid: 0x1004, full: true }),
    );
  });

  it('supports Missing-Feature Follow-Up mode with targeted feature recording and previous report ID', async () => {
    useOnboardingStore.setState({
      step: 'dossier',
      captureMode: 'followup',
      triage: bslSingleUsbTriage,
      dossier: {
        ...useOnboardingStore.getState().dossier,
        brand_and_model: 'Gweike G3',
        motion_kind: 'galvo',
      },
      evidence: { captureMode: 'followup' },
    });

    vi.mocked(invoke).mockResolvedValueOnce({
      count: 2,
      inbound: 1,
      elapsed: 500,
      bytes: 40,
      samples: [],
      frames: [
        { direction: 'out', us: 0, endpoint: 0x06, hex: 'feff0014' },
        { direction: 'in', us: 500, endpoint: 0x88, hex: 'feff0028' },
      ],
    });

    render(<LaserOnboardingDialog onClose={vi.fn()} />);

    expect(screen.getByTestId('missing-feature-checklist')).toBeTruthy();
    fireEvent.change(screen.getByTestId('followup-previous-report-input'), {
      target: { value: 'r-prev1234' },
    });
    expect(useOnboardingStore.getState().evidence.previous).toBe('r-prev1234');

    fireEvent.click(screen.getByTestId('followup-feature-work_light'));
    const recordBtn = screen.getByTestId('checklist-record-followup-work_light');
    fireEvent.click(recordBtn);

    await waitFor(() =>
      expect(useOnboardingStore.getState().evidence.sessions).toHaveLength(1),
    );
    expect(useOnboardingStore.getState().evidence.sessions?.[0].observed).toBe('work_light');
  });

  it('hides live USB buttons on macOS and enforces single-device scan safeguards on Windows', () => {
    // 1. On Windows without a scanned single USB device, live buttons stay hidden.
    useOnboardingStore.setState({
      step: 'dossier',
      triage: null,
      dossier: {
        ...useOnboardingStore.getState().dossier,
        brand_and_model: 'ACMER PM 30W',
        motion_kind: 'galvo',
      },
      evidence: {},
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.getByTestId('checklist-needs-single-usb')).toBeTruthy();
    expect(screen.queryByTestId('checklist-record-connect-btn')).toBeNull();
    cleanup();

    // 2. On macOS even with a scanned USB device, live buttons stay hidden and Windows notice appears.
    Object.defineProperty(navigator, 'platform', { value: 'MacIntel', configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: 'Mozilla/5.0 (Mac OS X 14_0)', configurable: true });
    useOnboardingStore.setState({
      step: 'dossier',
      triage: bslSingleUsbTriage,
      dossier: {
        ...useOnboardingStore.getState().dossier,
        brand_and_model: 'ACMER PM 30W',
        motion_kind: 'galvo',
      },
      evidence: {},
    });
    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.getByTestId('checklist-windows-only')).toBeTruthy();
    expect(screen.queryByTestId('checklist-record-connect-btn')).toBeNull();
  });

  it('does not mark Step 4 marking sweep recorded from a Step 3 framing recording with data-pipe traffic', () => {
    useOnboardingStore.setState({
      step: 'dossier',
      triage: bslSingleUsbTriage,
      dossier: {
        ...useOnboardingStore.getState().dossier,
        brand_and_model: 'ACMER PM 30W',
        motion_kind: 'galvo',
      },
      evidence: {
        sessions: [
          {
            source: 'usb',
            observed: 'frame',
            trace: {
              count: 4,
              inbound: 2,
              elapsed: 1000,
              bytes: 120,
              dataOut: 1,
              dataIn: 1,
              samples: [],
              frames: [
                { direction: 'out', us: 0, endpoint: 0x02, hex: '01020304' },
                { direction: 'in', us: 500, endpoint: 0x84, hex: '05060708' },
              ],
            },
          },
        ],
      },
    });

    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.getByTestId('checklist-step-3').textContent).toContain('USB traffic recorded');
    expect(screen.getByTestId('checklist-step-4').textContent).not.toContain('USB traffic recorded');
  });

  it('tracks camera and board_revision recordings independently in Missing-Feature Follow-Up mode', () => {
    useOnboardingStore.setState({
      step: 'dossier',
      captureMode: 'followup',
      followupFeatures: ['camera', 'board_revision'],
      triage: bslSingleUsbTriage,
      dossier: {
        ...useOnboardingStore.getState().dossier,
        brand_and_model: 'ACMER PM 30W',
        motion_kind: 'galvo',
      },
      evidence: {
        captureMode: 'followup',
        followupFeatures: ['camera', 'board_revision'],
        sessions: [
          {
            source: 'usb',
            observed: 'camera',
            trace: {
              count: 2,
              inbound: 1,
              elapsed: 500,
              bytes: 64,
              samples: [],
              frames: [
                { direction: 'out', us: 0, endpoint: 0x06, hex: 'feff0014' },
                { direction: 'in', us: 500, endpoint: 0x88, hex: 'feff0028' },
              ],
            },
          },
        ],
      },
    });

    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.getByTestId('followup-feature-row-camera').textContent).toContain('USB traffic recorded');
    expect(screen.getByTestId('followup-feature-row-board_revision').textContent).not.toContain('USB traffic recorded');
  });

  it('preserves previous report ID across a fresh baseline and attached scan', async () => {
    vi.mocked(onboardingService.captureBaseline).mockResolvedValueOnce(1);
    vi.mocked(onboardingService.captureAttached).mockResolvedValueOnce(bslSingleUsbTriage);

    useOnboardingStore.setState({
      captureMode: 'followup',
      evidence: { captureMode: 'followup', previous: 'r-prev-9999' },
    });

    await useOnboardingStore.getState().captureBaseline();
    expect(useOnboardingStore.getState().evidence.previous).toBe('r-prev-9999');

    await useOnboardingStore.getState().captureAttached();
    expect(useOnboardingStore.getState().evidence.previous).toBe('r-prev-9999');
  });

  it('preserves previous report ID when excluding a camera or USB hub accessory during scanning', async () => {
    const hub = {
      vendor_id: 0x05e3,
      product_id: 0x0610,
      device_class: 9,
      device_subclass: 0,
      device_protocol: 0,
      manufacturer: 'Generic',
      product: 'USB Hub',
      interfaces: [{ number: 0, class: 9, subclass: 0, protocol: 0 }],
      bus_id: '1',
      port_numbers: [2],
    };
    const camera = { display_name: 'Laser Cam', backend_kind: 'avfoundation' };
    const diffWithAccessories = {
      ...bslSingleUsbTriage.diff,
      usb_devices: [...bslSingleUsbTriage.diff.usb_devices, hub],
      cameras: [camera],
    };
    vi.mocked(onboardingService.setExcludedDevices)
      .mockResolvedValueOnce({ ...bslSingleUsbTriage, diff: { ...diffWithAccessories, cameras: [] } })
      .mockResolvedValueOnce(bslSingleUsbTriage);

    useOnboardingStore.setState({
      step: 'found',
      captureMode: 'followup',
      rawDiff: diffWithAccessories,
      triage: { ...bslSingleUsbTriage, diff: diffWithAccessories },
      evidence: { captureMode: 'followup', previous: 'r-keep-prev' },
    });

    await useOnboardingStore.getState().toggleItemIncluded('camera:avfoundation:Laser Cam:0');
    expect(useOnboardingStore.getState().evidence.previous).toBe('r-keep-prev');

    await useOnboardingStore.getState().toggleItemIncluded('usb:1:2:05e3:0610');
    expect(useOnboardingStore.getState().evidence.previous).toBe('r-keep-prev');
  });

  it('shows USB traffic recorded after a successful retry following an incomplete first attempt', () => {
    useOnboardingStore.setState({
      step: 'dossier',
      triage: bslSingleUsbTriage,
      dossier: {
        ...useOnboardingStore.getState().dossier,
        brand_and_model: 'ACMER PM 30W',
        motion_kind: 'galvo',
      },
      evidence: {
        sessions: [
          {
            source: 'usb',
            observed: 'frame',
            trace: {
              count: 1,
              inbound: 0,
              elapsed: 500,
              bytes: 32,
              samples: [],
              frames: [{ direction: 'out', us: 0, endpoint: 0x06, hex: 'feff0014' }],
            },
          },
          {
            source: 'usb',
            observed: 'frame',
            trace: {
              count: 2,
              inbound: 1,
              elapsed: 500,
              bytes: 64,
              samples: [],
              frames: [
                { direction: 'out', us: 0, endpoint: 0x06, hex: 'feff0014' },
                { direction: 'in', us: 250, endpoint: 0x88, hex: 'feff0028' },
              ],
            },
          },
          {
            source: 'usb',
            observed: 'parameters',
            trace: {
              count: 1,
              inbound: 0,
              elapsed: 500,
              bytes: 32,
              samples: [],
              frames: [{ direction: 'out', us: 0, endpoint: 0x02, hex: '01020304' }],
            },
          },
          {
            source: 'usb',
            observed: 'parameters',
            trace: {
              count: 2,
              inbound: 1,
              elapsed: 800,
              bytes: 96,
              dataOut: 1,
              dataIn: 1,
              samples: [],
              frames: [
                { direction: 'out', us: 0, endpoint: 0x02, hex: '01020304' },
                { direction: 'in', us: 400, endpoint: 0x84, hex: '05060708' },
              ],
            },
          },
        ],
      },
    });

    render(<LaserOnboardingDialog onClose={vi.fn()} />);
    expect(screen.getByTestId('checklist-step-3').textContent).toContain('USB traffic recorded');
    expect(screen.getByTestId('checklist-step-4').textContent).toContain('USB traffic recorded');
  });
});
