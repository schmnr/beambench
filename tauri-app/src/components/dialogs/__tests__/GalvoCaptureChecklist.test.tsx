import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '../../../services/invoke';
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
});
