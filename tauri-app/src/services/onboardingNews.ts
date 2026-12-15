import { useRemoteHostStore } from '../stores/remoteHostStore';
import {
  controllerSetup, type ObservedSerialPort, type OnboardingTriageResult, type RememberedLaser,
} from '../types/onboarding';
import { invoke } from './invoke';
import { onboardingService } from './onboardingService';

export type OnboardingStepKind =
  | 'read_status'
  | 'cold_start_status'
  | 'stop'
  | 'wait_job'
  | 'beam_off_job'
  | 'low_power_mark';

export interface LaserNews {
  laser_id: string;
  new_steps: OnboardingStepKind[];
  new_recording_requests: {
    id: string;
    title_key: string;
    instruction_key: string;
    max_seconds: number;
  }[];
  /** Laser catalog facts that change this galvo laser's setup. */
  galvo_facts?: string[];
}

export interface StartupNotice {
  laser: RememberedLaser;
  news: LaserNews;
}

export function canProbeSerial(triage: OnboardingTriageResult) {
  return triage.diff.serial_ports.length > 0 && (
    triage.summary_code === 'onboarding.triage.serial_unavailable' ||
    (triage.summary_code === 'onboarding.triage.serial_needs_probe' && !triage.probe_transcript.length)
  );
}

export function matchesLaserPort(laser: RememberedLaser, port: ObservedSerialPort) {
  const fp = laser.fingerprint;
  return fp.transport === 'serial' && port.vid != null && port.pid != null &&
    fp.vendor_id === port.vid && fp.product_id === port.pid;
}

export type ResumeMatch = 'pending' | 'matched' | 'mismatch';

/** A board name as galvo setup writes it into a signature. */
function signatureBoardName(name: string) {
  return Array.from(name, (c) => (/^[A-Za-z0-9 ._-]$/.test(c) ? c : '_')).join('');
}

/**
 * Whether the plugged-in BSL board can be the one galvo setup remembered.
 * The board name tells two lasers with this board apart when both are known.
 */
function sameGalvoBoard(signature: string | null | undefined, triage: OnboardingTriageResult) {
  const remembered = signature?.match(/^bsl1;board=([^;]*);/)?.[1];
  if (!remembered || remembered === '-') return true;
  const names = triage.diff.usb_devices
    .filter((board) => board.known_hint === 'bsl_sea_laser' || board.known_hint === 'bsl_unverified')
    .map((board) => board.product?.trim())
    .filter((name): name is string => !!name);
  return names.length !== 1 || signatureBoardName(names[0]) === remembered;
}

export function resumeMatch(
  laser: RememberedLaser,
  news: LaserNews | undefined,
  triage: OnboardingTriageResult,
  probedPort: string | null,
): ResumeMatch {
  if (triage.tier === 'no_device_detected') return 'pending';
  const saved = laser.fingerprint;
  const found = triage.fingerprint;
  if (laser.id !== news?.laser_id || !saved) return 'mismatch';
  const signature = saved.reply_signature;
  if (saved.generic_bridge && !signature?.trim()) return 'mismatch';

  // Before the probe the scan fingerprint can describe a different port.
  if (canProbeSerial(triage)) {
    return triage.diff.serial_ports.some((port) => matchesLaserPort(laser, port)) ? 'pending' : 'mismatch';
  }
  if (!found || saved.key !== found.key || saved.transport !== found.transport ||
    (found.generic_bridge && !signature?.trim())) return 'mismatch';
  // A scan cannot read a galvo laser's settings files, so it has no setup
  // signature to compare with the one galvo setup remembered.
  if (signature && triage.matched_adapter !== 'bsl' && signature !== found.reply_signature) {
    return 'mismatch';
  }
  if (triage.matched_adapter === 'bsl' && !sameGalvoBoard(signature, triage)) return 'mismatch';

  // In a multi-device scan the first fingerprint need not be the supported board.
  if (triage.tier === 'known_protocol') {
    const target = controllerSetup(triage, probedPort);
    if (target.kind === 'serial') return matchesLaserPort(laser, target.port) ? 'matched' : 'mismatch';
    if (saved.transport !== 'raw_usb') return 'mismatch';
    let device;
    if (target.kind === 'usb') {
      device = target.device;
    } else if (triage.matched_adapter === 'bsl') {
      // Any BSL board counts, not only one that calls itself SEA-LASER.
      const boards = triage.diff.usb_devices.filter((board) =>
        board.known_hint === 'bsl_sea_laser' || board.known_hint === 'bsl_unverified');
      if (boards.length === 1) device = boards[0];
    }
    if (!device || device.vendor_id !== saved.vendor_id || device.product_id !== saved.product_id) {
      return 'mismatch';
    }
  }
  return 'matched';
}

export async function loadStartupNotice(): Promise<StartupNotice | null> {
  if (useRemoteHostStore.getState().enabled) return null;
  const items = await invoke<LaserNews[]>('onboarding_news');
  if (!items.length || useRemoteHostStore.getState().enabled) return null;

  // A laser can be forgotten between the news check and loading its name.
  const lasers = await onboardingService.listLasers();
  for (const news of items) {
    const laser = lasers.find((candidate) => candidate.id === news.laser_id);
    if (laser) return { laser, news };
  }
  return null;
}
