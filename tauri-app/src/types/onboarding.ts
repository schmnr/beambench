import type { BslSetupShape, ControllerModel } from './machine';

export interface ObservedUsbInterface {
  number: number;
  class: number;
  subclass: number;
  protocol: number;
  name?: string | null;
}

export interface ObservedUsbDevice {
  vendor_id: number;
  product_id: number;
  device_class: number;
  device_subclass: number;
  device_protocol: number;
  manufacturer?: string | null;
  product?: string | null;
  interfaces: ObservedUsbInterface[];
  bus_id: string;
  port_numbers: number[];
  driver?: string | null;
  known_hint?: string | null;
}

export interface ObservedSerialPort {
  port_name: string;
  vid?: number | null;
  pid?: number | null;
  manufacturer?: string | null;
  description?: string | null;
  driver?: string | null;
}

export interface ObservedCameraDevice {
  display_name: string;
  backend_kind: string;
}

export interface ObservedNetworkInterface {
  name: string;
  ipv4_kind: 'link_local' | 'private' | 'other' | 'none' | string;
  is_usb_like: boolean;
}

export interface EmptyScanCounts {
  usb_before: number;
  usb_after: number;
  serial_before: number;
  serial_after: number;
  usb_serial_after: number;
}

export interface HardwareDiff {
  empty_scan?: EmptyScanCounts;
  usb_devices: ObservedUsbDevice[];
  serial_ports: ObservedSerialPort[];
  cameras: ObservedCameraDevice[];
  network_interfaces: ObservedNetworkInterface[];
  unchanged_count: number;
}

export type OnboardingTier =
  | 'known_protocol'
  | 'known_transport_needs_review'
  | 'unknown_protocol'
  | 'no_device_detected';

export type FingerprintTransport = 'raw_usb' | 'serial' | 'network';

export interface LaserFingerprint {
  key: string;
  transport: FingerprintTransport;
  vendor_id?: number | null;
  product_id?: number | null;
  generic_bridge: boolean;
  reply_signature?: string | null;
}

export interface ParsedGrblSettings {
  travel_x_mm?: number | null;
  travel_y_mm?: number | null;
  s_value_max?: number | null;
  laser_mode?: boolean | null;
}

export type ProbeOutcome =
  | 'open_failed'
  | 'silent'
  | 'unreadable_bytes'
  | 'recognized'
  | 'unrecognized_reply';

export interface OnboardingProbeStep {
  baud: number;
  sent: string;
  reply_printable: string;
  reply_hex: string;
  outcome: ProbeOutcome;
}

export interface OnboardingTriageResult {
  tier: OnboardingTier;
  summary_code: string;
  matched_adapter?: ControllerModel | null;
  driver_warning_code?: string | null;
  diff: HardwareDiff;
  fingerprint?: LaserFingerprint | null;
  probe_transcript: OnboardingProbeStep[];
  parsed_grbl_settings?: ParsedGrblSettings | null;
}

export type MotionKind = 'gantry' | 'galvo' | 'unknown';

export interface OnboardingPeripherals {
  homing: boolean;
  autofocus: boolean;
  air_assist: boolean;
  door_interlock: boolean;
  camera: boolean;
  rotary: boolean;
}

export interface OnboardingDossierInput {
  brand_and_model: string;
  laser_sources: string;
  motion_kind: MotionKind;
  workspace_mm?: [number, number] | null;
  peripherals: OnboardingPeripherals;
  manual_url?: string | null;
  willing_to_test: boolean;
  notes: string;
}

export interface RememberedLaser {
  id: string;
  fingerprint: LaserFingerprint;
  brand_and_model: string;
  first_seen: string;
  last_report_sent?: string | null;
  last_report_id?: string | null;
  dismissed_notice_version?: string | null;
  wave_done: number;
  recordings_sent: string[];
  steps_passed: string[];
  galvo_shape?: BslSetupShape | null;
}

/** The last time galvo setup read a laser, worked or failed. */
export interface GalvoSetupRecord {
  record_id?: string | null;
  fingerprint: LaserFingerprint | null;
  shape: BslSetupShape | null;
  findings: string[];
  /** `read`, or `failed: ` and what went wrong. */
  outcome: string;
}

export function usbDeviceItemKey(dev: ObservedUsbDevice): string {
  const ports = dev.port_numbers.join('.');
  const vid = dev.vendor_id.toString(16).padStart(4, '0');
  const pid = dev.product_id.toString(16).padStart(4, '0');
  return `usb:${dev.bus_id}:${ports}:${vid}:${pid}`;
}

export function serialPortItemKey(port: ObservedSerialPort): string {
  return `serial:${port.port_name}`;
}

export function cameraDeviceItemKey(cam: ObservedCameraDevice, occurrence: number): string {
  return `camera:${cam.backend_kind}:${cam.display_name}:${occurrence}`;
}

export function networkInterfaceItemKey(iface: ObservedNetworkInterface): string {
  return `net:${iface.name}`;
}

/** Only pass the confirmed connection details out of the wizard. */
export type ControllerSetup =
  // Navigation only. This never selects a driver or applies a profile.
  | { kind: 'preset'; id: string; name: string; galvo: boolean }
  | { kind: 'serial'; port: ObservedSerialPort; baud: number;
      driver: 'grbl' | 'fluid_nc' | 'grbl_hal' | 'marlin' | 'snapmaker' | 'smoothieware' }
  | { kind: 'usb'; driver: 'lihuiyu' | 'jcz_galvo'; device?: ObservedUsbDevice }
  | { kind: 'discovery' }
  /** A galvo laser with a BSL board: galvo setup reads its own settings. */
  | { kind: 'bsl_setup' };

export function isProbedSerialDriver(
  model: string | null | undefined,
): model is Extract<ControllerSetup, { kind: 'serial' }>['driver'] {
  return model === 'grbl' || model === 'fluid_nc' || model === 'grbl_hal'
    || model === 'marlin' || model === 'snapmaker' || model === 'smoothieware';
}

export function controllerSetup(
  triage: OnboardingTriageResult,
  probedPort: string | null,
): ControllerSetup {
  const model = triage.matched_adapter;
  if (model === 'bsl') return { kind: 'bsl_setup' };
  if (model === 'lihuiyu_m2_nano' || model === 'jcz_lmc') {
    const jcz = model === 'jcz_lmc';
    const devices = triage.diff.usb_devices.filter((device) =>
      device.known_hint === (jcz ? 'jcz_lmc' : 'lihuiyu_ch341'));
    return {
      kind: 'usb', driver: jcz ? 'jcz_galvo' : 'lihuiyu',
      device: devices.length === 1 ? devices[0] : undefined,
    };
  }
  const port = triage.diff.serial_ports.find((candidate) => candidate.port_name === probedPort);
  const reply = triage.probe_transcript.find((step) => step.outcome === 'recognized');
  if (port && reply && isProbedSerialDriver(model)) {
    return { kind: 'serial', driver: model, port, baud: reply.baud };
  }
  // Boards configured through discovery have no serial connection form.
  return { kind: 'discovery' };
}

/** What a laser catalog refresh did. */
export type CatalogRefresh =
  | { status: 'updated'; serial: number }
  | { status: 'unchanged' }
  | { status: 'kept'; reason: string };

/** A machine preset published in the laser catalog. It is set up by galvo laser setup. */
export interface CatalogPreset {
  id: string;
  name: string;
  setup: 'bsl';
  /** Listed after the last machine whose id starts with this. */
  after?: string | null;
  /** By language code. English is always there. */
  description: Record<string, string>;
}
