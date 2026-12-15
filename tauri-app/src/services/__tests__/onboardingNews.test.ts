import { describe, expect, it } from 'vitest';
import { resumeMatch } from '../onboardingNews';
import type { OnboardingTriageResult, RememberedLaser } from '../../types/onboarding';

describe('resumeMatch', () => {
  it('matches a galvo laser remembered by its setup shape when its board is plugged in', () => {
    const fingerprint = {
      key: 'usb:04b4:1004', transport: 'raw_usb' as const, vendor_id: 0x04b4, product_id: 0x1004,
      generic_bridge: false,
    };
    const laser: RememberedLaser = {
      id: 'acmer', brand_and_model: 'ACMER PM', first_seen: '2026-12-15',
      fingerprint: { ...fingerprint, reply_signature: 'bsl1;board=ACMER;lcsparam.cfg=5:mopaPar;' },
      wave_done: 0, recordings_sent: [], steps_passed: [],
    };
    const board = {
      vendor_id: 0x04b4, product_id: 0x1004, device_class: 0, device_subclass: 0, device_protocol: 0,
      manufacturer: null, product: 'ACMER', serial_number: null, bus_id: '1', port_numbers: [1],
      interfaces: [], known_hint: 'bsl_unverified',
    };
    // A scan cannot read the settings files, so it has no signature.
    const triage = {
      tier: 'known_protocol', summary_code: 'onboarding.triage.known_protocol', matched_adapter: 'bsl',
      driver_warning_code: null, fingerprint: { ...fingerprint, reply_signature: null },
      diff: { usb_devices: [board], serial_ports: [], network_interfaces: [], cameras: [] },
      probe_transcript: [], parsed_grbl_settings: null,
    } as unknown as OnboardingTriageResult;
    const news = { laser_id: 'acmer', new_steps: [], new_recording_requests: [] };
    expect(resumeMatch(laser, news, triage, null)).toBe('matched');
  });
});
