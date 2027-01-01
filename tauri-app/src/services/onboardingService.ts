import type { MachineProfile } from '../types/machine';
import { invoke } from './invoke';
import type {
  CatalogPreset,
  CatalogRefresh,
  ControllerSetup,
  GalvoSetupRecord,
  LaserFingerprint,
  OnboardingDossierInput,
  OnboardingTriageResult,
  RememberedLaser,
} from '../types/onboarding';

export interface ArtisanStatus {
  watts: 2 | 10 | 20 | 40;
  safety_state: number | null;
  locked: boolean | null;
  emergency_triggered: boolean | null;
}

export const onboardingService = {
  artisanStatus: (portName: string) =>
    invoke<ArtisanStatus | null>('onboarding_artisan_status', { portName, confirmedIdle: true }),

  captureBaseline: () => invoke<number>('onboarding_capture_baseline'),

  captureAttached: (blind = false) => blind
    ? invoke<OnboardingTriageResult>('onboarding_capture_attached', { blind: true })
    : invoke<OnboardingTriageResult>('onboarding_capture_attached'),

  setExcludedDevices: (excludedItemKeys: string[]) =>
    invoke<OnboardingTriageResult>('onboarding_set_excluded_devices', {
      excludedItemKeys,
    }),

  createDraftProfile: (
    dossier: OnboardingDossierInput,
    target: Extract<ControllerSetup, { kind: 'serial' }>,
  ) => invoke<Pick<MachineProfile, 'id' | 'name' | 'bed_width_mm' | 'bed_height_mm'>>(
    'onboarding_create_draft_profile', {
      dossier,
      expectedPort: target.port.port_name,
      expectedAdapter: target.driver,
      expectedBaud: target.baud,
    },
  ),

  stageDossier: (dossier: OnboardingDossierInput) =>
    invoke<void>('onboarding_stage_dossier', { dossier }),

  /** What galvo laser setup last read (or a specific read by `recordId`), worked or failed. */
  galvoSetup: (recordId?: string | null) =>
    invoke<GalvoSetupRecord | null>(
      'onboarding_galvo_setup',
      recordId ? { recordId } : undefined,
    ),

  stageJczReview: (dossier: OnboardingDossierInput, jczPort: string) =>
    invoke<LaserFingerprint | null>('onboarding_stage_galvo_review', { dossier, jczPort }),

  stageGalvoReview: (dossier: OnboardingDossierInput, recordId?: string | null) =>
    invoke<void>(
      'onboarding_stage_galvo_review',
      recordId ? { dossier, recordId } : { dossier },
    ),

  runSafeProbe: (portName: string) =>
    invoke<OnboardingTriageResult>('onboarding_run_safe_probe', { portName }),

  rememberLaser: (
    fingerprint: LaserFingerprint,
    dossier: OnboardingDossierInput,
    markReportSent: boolean,
    recordingId?: string,
    reportId?: string,
  ) =>
    invoke<RememberedLaser>('onboarding_remember_laser', {
      fingerprint,
      dossier,
      markReportSent,
      ...(recordingId ? { recordingId } : {}),
      ...(reportId ? { reportId } : {}),
    }),

  dismissNotice: (id: string, appVersion: string) =>
    invoke<void>('onboarding_dismiss_notice', { id, appVersion }),

  listLasers: () => invoke<RememberedLaser[]>('onboarding_list_lasers'),

  forgetLaser: (id: string) => invoke<void>('onboarding_forget_laser', { id }),

  clearSession: () => invoke<void>('onboarding_clear_session'),

  /** Look for a newer signed laser catalog; the copy in use stays usable. */
  refreshLaserCatalog: () => invoke<CatalogRefresh>('laser_catalog_refresh'),

  /** Machine presets published in the laser catalog in use. */
  catalogPresets: () => invoke<CatalogPreset[]>('laser_catalog_presets'),
};
