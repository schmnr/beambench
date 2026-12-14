import { invoke } from './invoke';
import type {
  LaserFingerprint,
  OnboardingDossierInput,
  OnboardingTriageResult,
  RememberedLaser,
} from '../types/onboarding';

export const onboardingService = {
  captureBaseline: () => invoke<number>('onboarding_capture_baseline'),

  captureAttached: () => invoke<OnboardingTriageResult>('onboarding_capture_attached'),

  setExcludedDevices: (excludedItemKeys: string[]) =>
    invoke<OnboardingTriageResult>('onboarding_set_excluded_devices', {
      excludedItemKeys,
    }),

  stageDossier: (dossier: OnboardingDossierInput) =>
    invoke<void>('onboarding_stage_dossier', { dossier }),

  runSafeProbe: (portName: string) =>
    invoke<OnboardingTriageResult>('onboarding_run_safe_probe', { portName }),

  rememberLaser: (
    fingerprint: LaserFingerprint,
    dossier: OnboardingDossierInput,
    markReportSent: boolean,
  ) =>
    invoke<RememberedLaser>('onboarding_remember_laser', {
      fingerprint,
      dossier,
      markReportSent,
    }),

  dismissNotice: (id: string, appVersion: string) =>
    invoke<void>('onboarding_dismiss_notice', { id, appVersion }),

  listLasers: () => invoke<RememberedLaser[]>('onboarding_list_lasers'),

  forgetLaser: (id: string) => invoke<void>('onboarding_forget_laser', { id }),

  clearSession: () => invoke<void>('onboarding_clear_session'),
};
