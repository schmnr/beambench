import { create } from 'zustand';
import { onboardingService } from '../services/onboardingService';
import type {
  HardwareDiff,
  OnboardingDossierInput,
  OnboardingTriageResult,
} from '../types/onboarding';

export type OnboardingWizardStep = 'scan' | 'found' | 'dossier' | 'review' | 'sent';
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

interface OnboardingStoreState {
  step: OnboardingWizardStep;
  scanPhase: OnboardingScanPhase;
  baselineCount: number | null;
  rawDiff: HardwareDiff | null;
  triage: OnboardingTriageResult | null;
  excludedItemKeys: string[];
  networkOnly: boolean;
  dossier: OnboardingDossierInput;
  replyToEmail: string;
  busy: boolean;
  probing: boolean;
  error: string | null;
  submittedReportId: string | null;
  savedReportPath: string | null;
  remembered: boolean;

  reset: () => void;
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
    reportId?: string | null;
    savedPath?: string | null;
    remembered: boolean;
  }) => void;
  setError: (error: string | null) => void;
}

export const useOnboardingStore = create<OnboardingStoreState>((set, get) => ({
  step: 'scan',
  scanPhase: 'before',
  baselineCount: null,
  rawDiff: null,
  triage: null,
  excludedItemKeys: [],
  networkOnly: false,
  dossier: { ...INITIAL_DOSSIER, peripherals: { ...INITIAL_DOSSIER.peripherals } },
  replyToEmail: '',
  busy: false,
  probing: false,
  error: null,
  submittedReportId: null,
  savedReportPath: null,
  remembered: false,

  reset: () => {
    set({
      step: 'scan',
      scanPhase: 'before',
      baselineCount: null,
      rawDiff: null,
      triage: null,
      excludedItemKeys: [],
      networkOnly: false,
      dossier: { ...INITIAL_DOSSIER, peripherals: { ...INITIAL_DOSSIER.peripherals } },
      replyToEmail: '',
      busy: false,
      probing: false,
      error: null,
      submittedReportId: null,
      savedReportPath: null,
      remembered: false,
    });
    void onboardingService.clearSession().catch(() => {
      // Best-effort cleanup when closing the wizard.
    });
  },

  captureBaseline: async () => {
    set({ busy: true, error: null });
    try {
      const count = await onboardingService.captureBaseline();
      set({
        baselineCount: count,
        scanPhase: 'after',
        rawDiff: null,
        triage: null,
        excludedItemKeys: [],
        networkOnly: false,
        busy: false,
      });
    } catch (err) {
      set({ busy: false, error: String(err) });
    }
  },

  captureAttached: async () => {
    set({ busy: true, error: null });
    try {
      const triage = await onboardingService.captureAttached();
      set({
        rawDiff: triage.diff,
        triage,
        excludedItemKeys: [],
        networkOnly: false,
        step: 'found',
        busy: false,
      });
    } catch (err) {
      set({ busy: false, error: String(err) });
    }
  },

  toggleItemIncluded: async (itemKey: string) => {
    const current = get().excludedItemKeys;
    const next = current.includes(itemKey)
      ? current.filter((key) => key !== itemKey)
      : [...current, itemKey];
    set({ excludedItemKeys: next, error: null });
    try {
      const triage = await onboardingService.setExcludedDevices(next);
      set({ triage });
    } catch (err) {
      set({ excludedItemKeys: current, error: String(err) });
    }
  },

  runSafeProbe: async (portName: string) => {
    set({ probing: true, error: null });
    try {
      const triage = await onboardingService.runSafeProbe(portName);
      set({ triage, probing: false });
    } catch (err) {
      set({ probing: false, error: String(err) });
    }
  },

  skipToNetworkDossier: () => {
    set({
      networkOnly: true,
      rawDiff: null,
      triage: null,
      excludedItemKeys: [],
      step: 'dossier',
      error: null,
    });
  },

  updateDossier: (patch) => {
    set((state) => ({
      dossier: { ...state.dossier, ...patch },
      error: null,
    }));
  },

  setReplyToEmail: (replyToEmail) => set({ replyToEmail, error: null }),

  goToStep: (step) => set({ step, error: null }),

  stageAndReview: async () => {
    const { dossier } = get();
    set({ busy: true, error: null });
    try {
      await onboardingService.stageDossier(dossier);
      set({ step: 'review', busy: false });
      return true;
    } catch (err) {
      set({ busy: false, error: String(err) });
      return false;
    }
  },

  markSent: ({ reportId = null, savedPath = null, remembered }) => {
    set({
      submittedReportId: reportId,
      savedReportPath: savedPath,
      remembered,
      step: 'sent',
      error: null,
    });
  },

  setError: (error) => set({ error }),
}));
