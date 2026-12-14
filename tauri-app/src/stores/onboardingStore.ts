import { create } from 'zustand';
import { onboardingService } from '../services/onboardingService';
import type {
  HardwareDiff,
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

interface OnboardingStoreState {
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
  probedPort: string | null;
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

function initialState() {
  return {
    step: 'scan' as const,
    scanPhase: 'before' as const,
    baselineCount: null,
    rawDiff: null,
    triage: null,
    excludedItemKeys: [],
    networkOnly: false,
    dossier: { ...INITIAL_DOSSIER, peripherals: { ...INITIAL_DOSSIER.peripherals } },
    draftInput: null,
    replyToEmail: '',
    busy: false,
    probing: false,
    probedPort: null,
    delivering: false,
    error: null,
    submittedReportId: null,
    savedReportPath: null,
    remembered: false,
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
        const stale = String(err).includes('[onboarding_no_baseline]');
        set({
          ...rollback,
          ...(stale ? {
            step: 'scan' as const, scanPhase: 'before' as const, baselineCount: null,
            rawDiff: null, triage: null, excludedItemKeys: [], probedPort: null,
          } : {}),
          busy: false, probing: false, error: String(err),
        });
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

    captureBaseline: async () => {
      await run(async () => ({
        baselineCount: await onboardingService.captureBaseline(),
        scanPhase: 'after', probedPort: null, rawDiff: null, triage: null, excludedItemKeys: [], networkOnly: false,
      }));
    },

    captureAttached: async () => {
      await run(async () => {
        const triage = await onboardingService.captureAttached();
        return { rawDiff: triage.diff, triage, probedPort: null, excludedItemKeys: [], networkOnly: false, step: 'found' };
      });
    },

    toggleItemIncluded: async (itemKey) => {
      const current = get().excludedItemKeys;
      const next = current.includes(itemKey)
        ? current.filter((key) => key !== itemKey)
        : [...current, itemKey];
      await run(
        async () => {
          const triage = await onboardingService.setExcludedDevices(next);
          return { triage, probedPort: triage.probe_transcript.length ? get().probedPort : null };
        },
        { excludedItemKeys: next }, { excludedItemKeys: current },
      );
    },

    runSafeProbe: async (portName) => {
      await run(async () => ({ triage: await onboardingService.runSafeProbe(portName), probedPort: portName }), { probing: true });
    },

    skipToNetworkDossier: () => {
      if (get().busy) return;
      set({
        networkOnly: true,
        scanPhase: 'before',
        baselineCount: null,
        probedPort: null,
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

    goToStep: (step) => {
      if (!get().busy && !get().delivering) set({ step, error: null });
    },

    stageAndReview: () => run(async () => {
      const { dossier, networkOnly } = get();
      if (networkOnly) await onboardingService.clearSession();
      await onboardingService.stageDossier(dossier);
      return { step: 'review' };
    }),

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
  };
});
