import { addSession } from '../services/laserEvidenceSessions';
import { rememberDiscovery } from '../services/firstUse';
import { enrichSettings } from '../services/laserEvidenceDiscovery';
import { addTrial, type Phase } from '../services/laserEvidenceTrials';
import type { Settings } from '../services/laserEvidenceAnalysis';
import { fromFrames, hexLog, type Frame } from '../services/laserEvidenceFrames';
import { invoke } from '../services/invoke';
import type { Action, CaptureMode, Evidence, FollowupFeature, Mode, Trace } from '../services/laserEvidence';
import { useShallow } from 'zustand/react/shallow';
import { create } from 'zustand';
import { usbDeviceItemKey, cameraDeviceItemKey } from '../types/onboarding';
import { onboardingService, type ArtisanStatus } from '../services/onboardingService';
import type {
  HardwareDiff,
  LaserFingerprint,
  OnboardingDossierInput,
  OnboardingTriageResult,
} from '../types/onboarding';

export type OnboardingWizardStep = 'scan' | 'found' | 'dossier' | 'review' | 'sent' | 'draft' | 'simulate';
export type OnboardingScanPhase = 'before' | 'after';

const INITIAL_DOSSIER: OnboardingDossierInput = {
  brand_and_model: '',
  laser_sources: '',
  motion_kind: 'unknown',
  workspace_mm: null,
  peripherals: {
    homing: false,
    autofocus: false,
    air_assist: false,
    door_interlock: false,
    camera: false,
    rotary: false,
  },
  manual_url: null,
  willing_to_test: false,
  notes: '',
};

export type ReportProblem = '' | 'preset' | 'not_found' | 'connection' | 'disconnect' | 'other';
type ScanOutcome = 'scan_failed' | 'no_device_detected' | 'none_selected';

interface OnboardingStoreState {
  motionEdited: boolean;
  problem: ReportProblem;
  scanOutcome?: ScanOutcome;
  emptyScan?: HardwareDiff['empty_scan'];
  shareCounts: boolean;
  retryScan: () => void;
  evidence: Evidence;
  updateEvidence: (patch: Partial<Evidence>) => void;
  readSettings: (suggest: boolean) => Promise<boolean>;
  captureMode: CaptureMode;
  followupFeatures: FollowupFeature[];
  setCaptureMode: (mode: CaptureMode) => void;
  toggleFollowupFeature: (feature: FollowupFeature) => void;
  captureEvidence: (action: Action, local?: { mode: Mode; target: string } | { mode: 'rawUsb'; session?: boolean | 'normal'; observed?: string; trial?: Phase; visible?:boolean; correlate?: 'first'|'repeat' } | { mode: 'hexLog' } | { mode: "lanData"; target: string; adapter: string }) => Promise<boolean>;
  manualReport: () => void;
  manual: boolean;
  step: OnboardingWizardStep;
  scanPhase: OnboardingScanPhase;
  baselineCount: number | null;
  rawDiff: HardwareDiff | null;
  triage: OnboardingTriageResult | null;
  excludedItemKeys: string[];
  networkOnly: boolean;
  dossier: OnboardingDossierInput;
  draftInput: {
    triage: OnboardingTriageResult;
    probedPort: string;
    dossier: OnboardingDossierInput;
    model: string;
    width: string;
    height: string;
  } | null;
  replyToEmail: string;
  session: number;
  delivering: boolean;
  busy: boolean;
  probing: boolean;
  artisan: { port: string; result: ArtisanStatus | null } | null;
  readArtisan: (port: string) => Promise<void>;
  probedPort: string | null;
  error: string | null;
  sentWithBundle: boolean;
  submittedReportId: string | null;
  savedReportPath: string | null;
  remembered: boolean;
  advancedCapture: boolean;
  /** Which setup opened Review, even when it found no matching USB board. */
  galvoReview: 'bsl' | 'jcz' | null;
  /** The galvo review's details and setup read are staged and can be sent. */
  galvoStaged: boolean;
  /** The remembered laser a review is about: the one galvo setup remembered, or the one a request is for. */
  fingerprintOverride: LaserFingerprint | null;

  reset: () => void;
  restartScan: () => void;
  startReview: (
    dossier: OnboardingDossierInput,
    fingerprint: LaserFingerprint | null,
    jczPort?: string,
    recordId?: string | null,
  ) => Promise<void>;
  captureBaseline: () => Promise<void>;
  captureAttached: () => Promise<void>;
  toggleItemIncluded: (itemKey: string) => Promise<void>;
  runSafeProbe: (portName: string) => Promise<void>;
  skipToNetworkDossier: () => void;
  updateDossier: (patch: Partial<OnboardingDossierInput>) => void;
  setReplyToEmail: (email: string) => void;
  goToStep: (step: OnboardingWizardStep) => void;
  stageAndReview: () => Promise<boolean>;
  markSent: (result: {
    withBundle?: boolean;
    reportId?: string | null;
    savedPath?: string | null;
    remembered: boolean;
  }) => void;
  setError: (error: string | null) => void;
}

// Exclude accessories only if a single distinct USB control device remains.
// Composite, ambiguous and serial-only setups still require owner selection.
export function accessoryKeys(diff: HardwareDiff): string[] {
  const extras = diff.usb_devices.filter(d =>
    d.device_class === 9 || d.device_class === 14 ||
    ([0, 239].includes(d.device_class) && d.interfaces.some(i => i.class === 14) &&
      d.interfaces.every(i => [1, 14].includes(i.class))));
  const remaining = diff.usb_devices.filter(d => !extras.includes(d));
  if (remaining.length !== 1 || diff.serial_ports.length || diff.network_interfaces.length) return [];
  const device = remaining[0];
  const allowed = [2, 7, 10, 255];
  if (![0, 239, ...allowed].includes(device.device_class) ||
      device.interfaces.some(i => !allowed.includes(i.class)) ||
      (!device.interfaces.length && ![0, ...allowed].includes(device.device_class))) return [];
  const keys = extras.map(usbDeviceItemKey);
  const seen = new Map<string, number>();
  for (const camera of diff.cameras) {
    const id = cameraDeviceItemKey(camera, 0);
    const occurrence = seen.get(id) ?? 0;
    keys.push(cameraDeviceItemKey(camera, occurrence));
    seen.set(id, occurrence + 1);
  }
  return keys;
}

function isAccessoryItemKey(rawDiff: HardwareDiff | null, itemKey: string): boolean {
  if (!rawDiff) return false;
  if (itemKey.startsWith('camera:')) return true;
  const usb = rawDiff.usb_devices.find((d) => usbDeviceItemKey(d) === itemKey);
  if (!usb) return false;
  // Hub (9), Video/Camera (14), Audio (1), HID (3), or composite accessory interfaces.
  if ([1, 3, 9, 14].includes(usb.device_class)) return true;
  if (
    [0, 239].includes(usb.device_class) &&
    usb.interfaces.length > 0 &&
    usb.interfaces.every((i) => [1, 3, 9, 14].includes(i.class))
  ) {
    return true;
  }
  return false;
}

// A controller can tell us how the machine moves, but not which source is fitted.
// Keep the hint separate so a new device selection drops it and the user can correct it.
function reportDossier({ dossier, triage, motionEdited }: OnboardingStoreState): OnboardingDossierInput {
  if (motionEdited || dossier.motion_kind !== 'unknown' || triage?.tier !== 'known_protocol') return dossier;
  switch (triage.matched_adapter) {
    case 'bsl':
    case 'jcz_lmc':
      return { ...dossier, motion_kind: 'galvo' };
    case 'lihuiyu_m2_nano':
      return { ...dossier, motion_kind: 'gantry' };
    default:
      return dossier;
  }
}

export function useReportDossier() {
  return useOnboardingStore(useShallow(reportDossier));
}

function initialScan() {
  return {
    evidence: {} as Evidence,
    manual: false,
    scanOutcome: undefined,
    emptyScan: undefined,
    shareCounts: true,
    step: 'scan' as const,
    scanPhase: 'before' as const,
    baselineCount: null,
    rawDiff: null,
    triage: null,
    excludedItemKeys: [],
    networkOnly: false,
    draftInput: null,
    probing: false,
    artisan: null,
    probedPort: null,
  };
}

export function scanFailure(error: unknown) {
  const message = String(error);
  return {
    ...(message.includes('[onboarding_no_baseline]') ? { ...initialScan(), scanOutcome: 'scan_failed' as const } : {}),
    error: message,
  };
}

/** Laser details with nothing filled in. */
export function blankDossier(): OnboardingDossierInput {
  return { ...INITIAL_DOSSIER, peripherals: { ...INITIAL_DOSSIER.peripherals } };
}

function initialState() {
  return {
    ...initialScan(),
    dossier: blankDossier(),
    motionEdited: false,
    problem: '' as ReportProblem,
    replyToEmail: '',
    busy: false,
    delivering: false,
    error: null,
    sentWithBundle: false,
    submittedReportId: null,
    savedReportPath: null,
    remembered: false,
    advancedCapture: false,
    captureMode: 'full' as CaptureMode,
    followupFeatures: [] as FollowupFeature[],
    galvoReview: null,
    galvoStaged: false,
    fingerprintOverride: null,
  };
}

export const useOnboardingStore = create<OnboardingStoreState>((set, get) => {
  let clearing = Promise.resolve();
  // One selection mutation at a time. A reset invalidates both success and
  // failure handlers, even if a new wizard has already opened.
  async function run(
    operation: () => Promise<Partial<OnboardingStoreState>>,
    pending: Partial<OnboardingStoreState> = {},
    rollback: Partial<OnboardingStoreState> = {},
  ): Promise<boolean> {
    const { session, busy } = get();
    if (busy) return false;
    set({ ...pending, busy: true, error: null });
    try {
      await clearing;
      if (session !== get().session) return false;
      const result = await operation();
      if (session !== get().session) return false;
      set({ ...result, busy: false, probing: false });
      return true;
    } catch (err) {
      if (session === get().session) {
        set({ ...rollback, ...scanFailure(err), busy: false, probing: false });
      }
      return false;
    }
  }

  return {
    ...initialState(),
    session: 0,
    reset: () => {
      set({ ...initialState(), session: get().session + 1 });
      clearing = clearing.then(() => onboardingService.clearSession()).catch(() => {});
    },

    restartScan: () => {
      const { evidence, session } = get();
      set({
        ...initialScan(), session: session + 1, busy: false, error: null,
        fingerprintOverride: null, galvoReview: null, galvoStaged: false,
        evidence: {
          captureMode: evidence.captureMode,
          followupFeatures: evidence.followupFeatures,
          previous: evidence.previous,
        },
      });
      clearing = clearing.then(() => onboardingService.clearSession()).catch(() => {});
    },

    captureBaseline: async () => {
      await run(async () => {
        const current = get().evidence;
        return {
          ...initialScan(),
          evidence: {
            ...(current.unknown ? { unknown: true } : {}),
            ...(current.captureMode ? { captureMode: current.captureMode } : {}),
            ...(current.followupFeatures?.length ? { followupFeatures: current.followupFeatures } : {}),
            ...(current.previous ? { previous: current.previous } : {}),
          },
          baselineCount: await onboardingService.captureBaseline(),
          scanPhase: 'after',
        };
      }, {}, { scanOutcome: 'scan_failed' });
    },

    captureAttached: async () => {
      await run(async () => {
        const session = get().session;
        const scanned = await onboardingService.captureAttached(get().evidence.unknown === true);
        if (session !== get().session) return {};
        const rawDiff = scanned.diff;
        const excludedItemKeys = accessoryKeys(rawDiff);
        const triage = excludedItemKeys.length ? await onboardingService.setExcludedDevices(excludedItemKeys) : scanned;
        const current = get().evidence;
        const kept = {
          ...(current.captureMode ? { captureMode: current.captureMode } : {}),
          ...(current.followupFeatures?.length ? { followupFeatures: current.followupFeatures } : {}),
          ...(current.previous ? { previous: current.previous } : {}),
        };
        return {
          evidence: triage.tier === 'unknown_protocol' && !triage.matched_adapter ? { ...kept, unknown: true } : kept,
          rawDiff, triage, artisan: null, probedPort: null, excludedItemKeys, networkOnly: false, scanOutcome: undefined, step: 'found',
        };
      }, {}, { scanOutcome: 'scan_failed' });
    },

    toggleItemIncluded: async (itemKey) => {
      const current = get().excludedItemKeys;
      const next = current.includes(itemKey)
        ? current.filter((key) => key !== itemKey)
        : [...current, itemKey];
      await run(
        async () => {
          const prevKey = get().triage?.fingerprint?.key;
          const triage = await onboardingService.setExcludedDevices(next);
          const ev = get().evidence;
          const nextKey = triage.fingerprint?.key;
          const keepPrevious =
            Boolean(ev.previous) &&
            (isAccessoryItemKey(get().rawDiff, itemKey) ||
              (Boolean(prevKey) && prevKey === nextKey));
          const kept = {
            ...(ev.captureMode ? { captureMode: ev.captureMode } : {}),
            ...(ev.followupFeatures?.length ? { followupFeatures: ev.followupFeatures } : {}),
            ...(keepPrevious ? { previous: ev.previous } : {}),
          };
          return {
            evidence: triage.tier === 'unknown_protocol' && !triage.matched_adapter ? { ...kept, unknown: true } : kept,
            triage, probedPort: triage.probe_transcript.length ? get().probedPort : null,
          };
        },
        { excludedItemKeys: next, artisan: null }, { excludedItemKeys: current },
      );
    },

    readArtisan: async (port) => {
      await run(async () => ({ artisan: { port, result: await onboardingService.artisanStatus(port) } }),
        { probing: true, artisan: null });
    },

    runSafeProbe: async (portName) => {
      await run(async () => ({ triage: await onboardingService.runSafeProbe(portName), probedPort: portName }), { probing: true, artisan: null });
    },

    manualReport: () => {
      const { busy, triage, scanOutcome, excludedItemKeys, evidence } = get();
      if (busy) return;
      // Retain only counts from an unfiltered empty scan. Never copy the
      // device diff or a prior scan into a manual report.
      const outcome = scanOutcome ?? (triage?.tier === 'no_device_detected'
        ? (excludedItemKeys.length ? 'none_selected' : 'no_device_detected') : undefined);
      set({
        ...initialScan(),
        evidence: {
          ...(evidence.captureMode ? { captureMode: evidence.captureMode } : {}),
          ...(evidence.followupFeatures?.length ? { followupFeatures: evidence.followupFeatures } : {}),
          ...(evidence.previous ? { previous: evidence.previous } : {}),
        },
        manual: true,
        shareCounts: get().shareCounts,
        scanOutcome: outcome,
        emptyScan: outcome === 'no_device_detected' && !excludedItemKeys.length &&
          triage?.tier === 'no_device_detected' ? triage.diff.empty_scan : undefined,
        step: 'dossier',
        error: null,
      });
    },

    retryScan: () => {
      const { busy, delivering, galvoReview, manual, fingerprintOverride, dossier, motionEdited } = get();
      if (busy || delivering || (!manual && (!galvoReview || fingerprintOverride))) return;
      clearing = clearing.then(() => onboardingService.clearSession()).catch(() => {});
      set({
        ...initialScan(), galvoReview: null,
        galvoStaged: false, fingerprintOverride: null, error: null,
        // Motion inferred from setup belongs to that board, not the next scan.
        dossier: galvoReview && !motionEdited ? { ...dossier, motion_kind: 'unknown' } : dossier,
      });
    },

    setCaptureMode: (captureMode) => {
      if (get().busy) return;
      set((s) => ({
        captureMode,
        evidence: { ...s.evidence, captureMode: captureMode === 'followup' ? 'followup' : undefined },
        error: null,
      }));
    },

    toggleFollowupFeature: (feature) => {
      if (get().busy) return;
      set((s) => {
        const next = s.followupFeatures.includes(feature)
          ? s.followupFeatures.filter((item) => item !== feature)
          : [...s.followupFeatures, feature];
        return {
          followupFeatures: next,
          evidence: { ...s.evidence, followupFeatures: next.length ? next : undefined },
          error: null,
        };
      });
    },

    updateEvidence: (patch) => {
      if (!get().busy) set((s) => ({ evidence: { ...s.evidence, ...(("idle" in patch || "connect" in patch) ? { baseline: undefined } : {}), ...patch }, error: null }));
    },

    readSettings: (suggest) => run(async () => {
      const records = await invoke<Settings[] | null>('onboarding_settings', get().evidence.unknown ? { suggest:false, unknown:true } : { suggest });
      if (!records) return {};
      return { evidence: { ...get().evidence, configuration: get().evidence.unknown ? enrichSettings(records) : records } };
    }),

    captureEvidence: (action, local) => run(async () => {
      const { triage, evidence } = get();
      if (local?.mode === 'lanData' || local?.mode === 'hexLog') {
        const params = local.mode === 'lanData' ? { endpoint: local.target, adapter: local.adapter } : {};
        const result = await invoke<Frame[] | string | null>('onboarding_payload', { ...params, seconds: evidence.limit ?? 12 });
        if (result === null) return {};
        try {
          const trace = typeof result === 'string' ? hexLog(result) : fromFrames(result);
          return { evidence: { ...evidence, baseline: undefined, [action]: { trace, source: local.mode, share: [] } } };
        } catch { throw new Error('No usable transfers. Check log format, order and size.'); }
      }
      if (local && local.mode !== 'rawUsb' && 'target' in local) {
        const trace = await invoke<Trace>('onboarding_observe', { ...local, seconds: evidence.limit ?? 12 });
        return { evidence: { ...evidence, baseline: undefined, [action]: { trace, source: local.mode, share: [] } } };
      }
      const devices = triage?.diff.usb_devices ?? [];
      if (devices.length !== 1) throw new Error('Select just one USB controller.');
      const trace = await invoke<Trace>('onboarding_passive_usb', {
        ...(local?.mode==='rawUsb' && local.visible ? {visible:true} : {}),
        ...(local?.mode==='rawUsb' && local.correlate ? {correlate:true} : {}),
        ...(evidence.unknown ? { unknown:true } : {}), vid: devices[0].vendor_id, pid: devices[0].product_id, full: local?.mode === 'rawUsb', seconds: local?.mode==='rawUsb' && local.session ? (local.session === 'normal' ? 120 : 30) : evidence.limit ?? 12,
      });
      if (local?.mode==='rawUsb' && local.session) {
        try {
          return { evidence: { ...evidence, sessions:addSession(evidence.sessions??[],{trace,source:'usb',observed:local.observed??'unspecified'}) } };
        } catch { throw new Error('Session limit reached or no transfers recorded.'); }
      }
      if (local?.mode==='rawUsb' && local.correlate==='repeat') {
        if (!evidence.connect?.trace.frames?.length || !trace.frames?.length) throw new Error('Missing capture');
        return { evidence: { ...evidence, baseline:undefined, connect:{...evidence.connect,trace:{...evidence.connect.trace,repeat:trace}} } };
      }
      if (local?.mode === 'rawUsb' && local.trial) {
        if (!trace.frames?.length) throw new Error('No USB payloads in this recording.');
        try {
          const trials = addTrial(evidence.trials ?? [], { task: 'refresh', phase: local.trial, source: 'usb', markers:trace.markers, markersLimited:trace.markersLimited, frames: trace.frames });
          return { evidence: { ...evidence, trials } };
        } catch { throw new Error('Comparison limit exceeded. Remove an example and retry.'); }
      }
      return { evidence: { ...evidence, baseline: undefined, [action]: { trace, source: 'usbpcap', share: [] } } };
    }),

    skipToNetworkDossier: () => {
      const { busy, evidence } = get();
      if (busy) return;
      set({
        ...initialScan(),
        evidence: {
          ...(evidence.captureMode ? { captureMode: evidence.captureMode } : {}),
          ...(evidence.followupFeatures?.length ? { followupFeatures: evidence.followupFeatures } : {}),
          ...(evidence.previous ? { previous: evidence.previous } : {}),
        },
        networkOnly: true,
        step: 'dossier',
        error: null,
      });
    },

    updateDossier: (patch) => {
      set((state) => ({
        dossier: { ...state.dossier, ...patch },
        motionEdited: state.motionEdited || 'motion_kind' in patch,
        ...("brand_and_model" in patch ? { evidence: { ...state.evidence, baseline: undefined } } : {}),
        error: null,
      }));
    },

    setReplyToEmail: (replyToEmail) => set({ replyToEmail, error: null }),

    goToStep: (step) => {
      if (!get().busy && !get().delivering) set({ step, error: null });
    },

    startReview: async (dossier, fingerprint, jczPort, recordId) => {
      // Straight to Review: the scan step is never shown on the way.
      set({
        ...initialState(),
        session: get().session + 1,
        step: 'review', dossier, galvoReview: jczPort === undefined ? 'bsl' : 'jcz',
        fingerprintOverride: fingerprint, busy: true,
      });
      const { session } = get();
      try {
        await clearing;
        if (session !== get().session) return;
        let identity = fingerprint;
        if (jczPort === undefined) {
          await (recordId
            ? onboardingService.stageGalvoReview(dossier, recordId)
            : onboardingService.stageGalvoReview(dossier));
        } else {
          identity = await onboardingService.stageJczReview(dossier, jczPort);
        }
        if (session === get().session) {
          set({ busy: false, galvoStaged: true, fingerprintOverride: identity,
            ...(jczPort !== undefined && !identity ? { dossier: { ...dossier, motion_kind: 'unknown' } } : {}) });
        }
      } catch (err) {
        if (session === get().session) set({ busy: false, error: String(err) });
      }
    },

    stageAndReview: () => run(async () => {
      const { networkOnly } = get();
      const dossier = reportDossier(get());
      if (networkOnly || get().manual) await onboardingService.clearSession();
      await onboardingService.stageDossier(dossier);
      return { step: 'review' };
    }),

    markSent: ({ withBundle = false, reportId = null, savedPath = null, remembered }) => {
      if (reportId) rememberDiscovery(reportId);
      set({
        sentWithBundle: withBundle,
        submittedReportId: reportId,
        savedReportPath: savedPath,
        remembered,
        step: 'sent',
        error: null,
      });
    },

    setError: (error) => set({ error }),
  };
});
