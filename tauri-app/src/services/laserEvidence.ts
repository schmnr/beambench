import type { Trial } from './laserEvidenceTrials';
import type { CandidateResult, Feature, Outcome, Settings, Supplement } from './laserEvidenceAnalysis';
import type { OnboardingTriageResult } from '../types/onboarding';

export const transports = ['usb', 'serial', 'network', 'bluetooth', 'file', 'other'] as const;
export type Transport = typeof transports[number];
export type Action = 'idle' | 'connect';
export type Sample = { ms: number; endpoint: number; length: number; preview?: string };
export const followupFeatures = [
  'work_light',
  'frame',
  'rotary',
  'focus',
  'interlock',
  'sources',
  'camera',
  'board_revision',
] as const;
export type FollowupFeature = typeof followupFeatures[number];
export type CaptureMode = 'full' | 'followup';

export type Trace = {
  markers?: import('./laserEvidenceCorrelation').Marker[];
  markersLimited?: boolean;
  repeat?: Trace;
  offlineCheck?: { reader: 'bsl'; version: string; accepted: number; states: Record<string, number> };
  observedShapes?: Record<string, number>;
  dataOut?: number;
  dataIn?: number;
  count: number; inbound: number; bytes: number; elapsed: number; samples: Sample[]; frames?: import('./laserEvidenceFrames').Frame[];
};
export type Mode = 'serial' | 'network' | 'file' | 'bluetooth';
export type Attachment = {
  source: 'usbpcap' | 'csv' | 'hexLog' | 'fileData' | 'lanData' | Mode; trace: Trace; share: number[];
};
export const specFields = ['sourceRatings', 'pulseLimits', 'focusOffsets', 'auxControls', 'portAssignments', 'axisCalibration', 'sourceSwitch', 'delayModes', 'stopRecovery'] as const;
export type OwnerSpecs = Partial<Record<typeof specFields[number], string>>;

export function ownerSpecs(values?: OwnerSpecs): OwnerSpecs | undefined {
  const result: OwnerSpecs = {};
  for (const key of specFields) {
    const value = values?.[key]?.trim();
    if (value) result[key] = value.slice(0, 600);
  }
  return Object.keys(result).length ? result : undefined;
}

export type Evidence = {
  ownerSpecs?: OwnerSpecs;
  sessions?: import('./laserEvidenceSessions').Session[];
  projects?: import('./laserEvidenceSessions').ProjectSample[];
  unknown?: boolean;
  captureMode?: CaptureMode;
  followupFeatures?: FollowupFeature[];
  transport?: Transport; controller?: string; firmware?: string; software?: string;
  settings?: string; previous?: string; recordingId?: string; comparison?: string; request?: string; limit?: number;
  observed?: string; validation?: string; build?: string;
  trials?: Trial[]; configuration?: Settings[]; outcomes?: Partial<Record<Feature, Outcome>>;
  supplements?: Supplement[]; baseline?: CandidateResult;
  idle?: Attachment; connect?: Attachment;
};
export const maxFile = 512 * 1024;

export function detected(triage: OnboardingTriageResult | null, network: boolean): Transport {
  if (network || triage?.fingerprint?.transport === 'network') return 'network';
  if (triage?.fingerprint?.transport === 'serial' || triage?.diff.serial_ports.length) return 'serial';
  return triage?.diff.usb_devices.length ? 'usb' : 'other';
}

// Only duration, direction and size are accepted. No arbitrary message, host or filename fields.
export function importEvents(text: string): Trace {
  const lines = text.trim().split(/\r?\n/);
  if (text.length > maxFile || lines.shift()?.trim() !== 'ms,direction,length' ||
    !lines.length || lines.length > 20000) throw new Error('format');
  let elapsed = 0;
  let bytes = 0;
  let inbound = 0;
  const samples: Sample[] = [];
  for (const line of lines) {
    const match = /^(\d{1,6}),(in|out),(\d{1,7})$/.exec(line.trim());
    if (!match) throw new Error('format');
    const ms = Number(match[1]);
    const length = Number(match[3]);
    if (ms < elapsed || ms > 120000 || length < 1 || length > 1048576) throw new Error('range');
    elapsed = ms;
    bytes += length;
    if (match[2] === 'in') inbound++;
    if (samples.length < 16) samples.push({ ms, endpoint: match[2] === 'in' ? 128 : 0, length });
  }
  return { count: lines.length, inbound, bytes, elapsed, samples };
}

export function attachment(value?: Attachment) {
  if (!value) return undefined;
  const { source, trace, share } = value;
  const state = source === 'bluetooth';
  const file = source === 'file' || source === 'fileData';
  const measure = { hexLog: 'diagnostic bytes', fileData: 'export bytes', lanData: 'network payload bytes', serial: 'requested bytes', network: 'network event bytes', bluetooth: 'paired connection state',
    file: 'observed file size', usbpcap: 'USB transfers', csv: 'imported transfers' }[source];
  return {
    measure, source, offlineCheck: trace.offlineCheck, observedShapes: trace.observedShapes,
    dataOut: trace.dataOut, dataIn: trace.dataIn, count: trace.count, inbound: state || file ? undefined : trace.inbound, totalBytes: state || file ? undefined : trace.bytes, spanMs: trace.elapsed,
    loss: 'unknown', samples: trace.samples.slice(0, 16).map(({ ms, length, endpoint, preview }, index) => ({
      ms, length: state || file ? undefined : length,
      connected: state ? endpoint === 1 : undefined,
      fileBytes: file ? length : undefined,
      change: source === 'file' ? (endpoint ? 'modified' : 'created') : undefined,
      protocol: source === 'network' || source === 'lanData' ? (endpoint & 1 ? 'UDP' : 'TCP') : undefined,
      direction: file || state ? undefined : endpoint & 128 ? 'in' : 'out',
      endpoint: source === 'usbpcap' ? endpoint : undefined,
      prefixHex: source === 'usbpcap' && share.includes(index) && preview &&
        /^(?:[a-f0-9]{2}){1,32}$/.test(preview) ? preview : undefined,
    })),
  };
}

export function supportReport(e: Evidence, triage: OnboardingTriageResult | null, network: boolean) {
  const transport = e.transport ?? detected(triage, network);
  const missing = [
    !e.controller && 'controller', !e.firmware && 'firmware', !e.software && 'software',
    !e.settings && 'connection details', !e.observed && 'status observation',
    !e.connect && (transport === 'file' ? 'export observation' : 'connection trace'),
    transport !== 'file' && !e.idle && 'idle trace',
    (e.connect?.source === 'bluetooth' || e.idle?.source === 'bluetooth') && 'Bluetooth transfers',
    transport === 'file' && 'file format verification',
    !e.validation && 'owner validation',
  ].filter(Boolean);
  return {
    schema: 'laser-evidence-v1', transport, captureMode: e.captureMode,
    followupFeatures: e.followupFeatures?.length ? e.followupFeatures : undefined,
    priorReport: e.previous, previousScan: e.comparison, request: e.request,
    controller: e.controller, firmware: e.firmware, software: e.software, connection: e.settings,
    status: e.observed, featureFeedback: e.outcomes, priorComparison: e.baseline, ownerTest: e.validation, testedBuild: e.build,
    scan: triage?.tier ?? 'manual',
    serialUnavailable: triage?.driver_warning_code === 'onboarding.driver.serial_bridge_missing_port' &&
      !triage.probe_transcript.length ? 'bridge_without_new_port' : undefined,
    serialChecks: triage?.probe_transcript.length ?? 0,
    serialOpenFailures: triage?.probe_transcript.filter(step => step.outcome === 'open_failed').length ?? 0,
    serialSilent: triage?.probe_transcript.filter(step => step.outcome === 'silent').length ?? 0,
    serialResponses: triage?.probe_transcript.filter(step =>
      step.outcome === 'recognized' || step.outcome === 'unrecognized_reply' || step.outcome === 'unreadable_bytes'
    ).length ?? 0,
    recognized: triage?.tier === 'known_protocol', verifiedSupport: false,
    missing, idle: attachment(e.idle), connect: attachment(e.connect),
  };
}

// Compare only non-secret identity fields. Never return any contents from the old report.
export function compareReport(raw: string, current: OnboardingTriageResult | null) {
  const report = JSON.parse(raw);
  if (report?.source_context?.feature !== 'machine_onboarding' &&
      report?.bundle?.source_context?.feature !== 'machine_onboarding') throw new Error('report');
  const logs = report?.bundle?.recent_logs;
  if (!Array.isArray(logs)) throw new Error('report');
  const old = logs.filter((x) => x?.target === 'machine_onboarding')
    .map((x) => JSON.parse(x.message)).find((x) => x?.kind === 'triage')?.fingerprint;
  const now = current?.fingerprint;
  if (!old?.key || !now?.key || old.vendor_id == null || old.product_id == null ||
      now.vendor_id == null || now.product_id == null) return 'insufficient';
  if (old.transport !== now.transport || old.key !== now.key ||
      old.vendor_id !== now.vendor_id || old.product_id !== now.product_id) return 'different';
  if ((old.generic_bridge || now.generic_bridge) && (!old.reply_signature || !now.reply_signature)) return 'insufficient';
  if (old.reply_signature && now.reply_signature && old.reply_signature !== now.reply_signature) return 'different';
  return 'same';
}
