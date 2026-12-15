import { describe, expect, it } from 'vitest';
import { resumeMatch } from '../onboardingNews';
import type { OnboardingTriageResult, RememberedLaser } from '../../types/onboarding';

describe('resumeMatch', () => {
  const fingerprint = {
    key: 'usb:04b4:1004', transport: 'raw_usb' as const, vendor_id: 0x04b4, product_id: 0x1004,
    generic_bridge: false,
  };
  const galvoLaser = (board: string): RememberedLaser => ({
    id: 'acmer', brand_and_model: 'ACMER PM', first_seen: '2026-12-15',
    fingerprint: { ...fingerprint, reply_signature: `bsl1;board=${board};lcsparam.cfg=5:mopaPar;` },
    wave_done: 0, recordings_sent: [], steps_passed: [],
  });
  // A scan cannot read the settings files, so it has no signature.
  const scanOf = (product: string | null) => ({
    tier: 'known_protocol', summary_code: 'onboarding.triage.known_protocol', matched_adapter: 'bsl',
    driver_warning_code: null, fingerprint: { ...fingerprint, reply_signature: null },
    diff: {
      usb_devices: [{
        vendor_id: 0x04b4, product_id: 0x1004, device_class: 0, device_subclass: 0, device_protocol: 0,
        manufacturer: null, product, serial_number: null, bus_id: '1', port_numbers: [1],
        interfaces: [], known_hint: 'bsl_unverified',
      }],
      serial_ports: [], network_interfaces: [], cameras: [],
    },
    probe_transcript: [], parsed_grbl_settings: null,
  }) as unknown as OnboardingTriageResult;
  const news = { laser_id: 'acmer', new_steps: [], new_recording_requests: [] };

  it('matches a galvo laser remembered by its setup shape when its board is plugged in', () => {
    expect(resumeMatch(galvoLaser('ACMER'), news, scanOf('ACMER'), null)).toBe('matched');
  });

  it('does not follow one galvo laser\'s news on another plugged-in BSL board', () => {
    expect(resumeMatch(galvoLaser('SEA-LASER'), news, scanOf('ACMER'), null)).toBe('mismatch');
  });

  it('matches when either side does not know the board name', () => {
    expect(resumeMatch(galvoLaser('-'), news, scanOf('ACMER'), null)).toBe('matched');
    expect(resumeMatch(galvoLaser('ACMER'), news, scanOf(null), null)).toBe('matched');
  });
});
