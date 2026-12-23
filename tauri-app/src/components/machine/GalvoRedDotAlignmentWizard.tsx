import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import {
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  Check,
  Crosshair,
  Flame,
  RotateCcw,
  Scan,
  TriangleAlert,
} from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import type { GalvoProfileSettings, MachineProfile } from '../../types/machine';

type GalvoSource = GalvoProfileSettings['sources'][number];
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter } from '../shared/DialogPrimitives';
import { NumberInput } from '../shared/NumberInput';
import { SegmentedControl } from '../shared/SegmentedControl';
import { Select, type SelectOption } from '../shared/Select';
import { MachineStateBanner } from './MachineStateBanner';

type WizardStep = 1 | 2 | 3 | 4;
type OffsetStepKey = '0.1' | '1';
type ScaleStepKey = '0.2' | '1';

const MIN_SQUARE_MM = 10;
const MAX_SQUARE_MM = 80;
const DEFAULT_SQUARE_MM = 25;
const POINTER_OFFSET_LIMIT_MM = 25;
const POINTER_SCALE_MIN_PCT = 50;
const POINTER_SCALE_MAX_PCT = 150;
const SCALE_AXIS_X = 'x' as const;
const SCALE_AXIS_Y = 'y' as const;

function round2(value: number): number {
  return Math.round(value * 100) / 100;
}

function clampOffset(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return round2(Math.min(POINTER_OFFSET_LIMIT_MM, Math.max(-POINTER_OFFSET_LIMIT_MM, value)));
}

function clampScale(value: number): number {
  if (!Number.isFinite(value)) return 100;
  return round2(Math.min(POINTER_SCALE_MAX_PCT, Math.max(POINTER_SCALE_MIN_PCT, value)));
}

function safeDefaultsForSource(source: GalvoSource | undefined): {
  speedMmS: number;
  powerPct: number;
  frequencyKhz: number;
  pulseWidthNs: number | null;
} {
  if (!source) {
    return { speedMmS: 1000, powerPct: 20, frequencyKhz: 40, pulseWidthNs: null };
  }
  const maxPower = Math.min(100, source.max_power_percent ?? 100);
  const baseSpeed = source.kind === 'co2' || source.kind === 'diode' ? 500 : source.kind === 'uv' ? 800 : 1000;
  const basePower = source.kind === 'co2' ? 15 : source.kind === 'uv' ? 25 : 20;
  const freqMin = source.frequency_khz_min ?? 20;
  const freqMax = source.frequency_khz_max ?? 100;
  const defaultFreq = Math.min(freqMax, Math.max(freqMin, source.default_frequency_khz ?? 40));
  const supportsPw = Boolean(source.adjustable_pulse_width) || (source.pulse_widths_ns?.length ?? 0) > 0;
  const defaultPw = supportsPw
    ? (source.pulse_widths_ns?.[0] ?? 60)
    : null;
  return {
    speedMmS: baseSpeed,
    powerPct: Math.min(maxPower, basePower),
    frequencyKhz: defaultFreq,
    pulseWidthNs: defaultPw,
  };
}

export interface GalvoRedDotAlignmentWizardProps {
  profile: MachineProfile;
  bsl: boolean;
  jcz: boolean;
  onClose: () => void;
  onSaved?: () => void;
}

/**
 * 4-step guided wizard to align a BSL or JCZ galvo red-dot framing pointer
 * against a burned centered reference square with real-time offset & scale
 * nudging. Closing or cancelling at any step always stops active framing
 * cleanly without persisting partial changes.
 */
export function GalvoRedDotAlignmentWizard({
  profile,
  bsl,
  jcz,
  onClose,
  onSaved,
}: GalvoRedDotAlignmentWizardProps) {
  const { t } = useTranslation();
  const sessionState = useMachineStore((s) => s.sessionState);
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const jobProgress = useMachineStore((s) => s.jobProgress);
  const loadProfiles = useMachineStore((s) => s.loadProfiles);
  const finishFraming = useMachineStore((s) => s.finishFraming);
  const emergencyStop = useMachineStore((s) => s.emergencyStop);

  const galvo = profile.galvo;
  const maxSquareMm = useMemo(() => {
    if (!galvo) return MAX_SQUARE_MM;
    const fieldLimit = Math.floor(Math.min(galvo.field_width_mm, galvo.field_height_mm) * 0.9);
    return Math.max(MIN_SQUARE_MM, Math.min(MAX_SQUARE_MM, fieldLimit));
  }, [galvo]);

  const initialSource = galvo?.sources[0];
  const initialDefaults = useMemo(() => safeDefaultsForSource(initialSource), [initialSource]);

  const [step, setStep] = useState<WizardStep>(1);
  const [sizeMm, setSizeMm] = useState(() => Math.min(DEFAULT_SQUARE_MM, maxSquareMm));
  const [sourceId, setSourceId] = useState(() => initialSource?.id ?? '');
  const [speedMmS, setSpeedMmS] = useState(() => initialDefaults.speedMmS);
  const [powerPct, setPowerPct] = useState(() => initialDefaults.powerPct);
  const [frequencyKhz, setFrequencyKhz] = useState(() => initialDefaults.frequencyKhz);
  const [pulseWidthNs, setPulseWidthNs] = useState<number | null>(() => initialDefaults.pulseWidthNs);

  const [offsetX, setOffsetX] = useState(() => clampOffset(galvo?.pointer_offset_x_mm ?? 0));
  const [offsetY, setOffsetY] = useState(() => clampOffset(galvo?.pointer_offset_y_mm ?? 0));
  const [scaleX, setScaleX] = useState(() => clampScale(galvo?.pointer_scale_x_pct ?? 100));
  const [scaleY, setScaleY] = useState(() => clampScale(galvo?.pointer_scale_y_pct ?? 100));
  const [offsetStep, setOffsetStep] = useState<OffsetStepKey>('0.1');
  const [scaleStep, setScaleStep] = useState<ScaleStepKey>('0.2');

  const [burning, setBurning] = useState(false);
  const [burned, setBurned] = useState(false);
  const [framing, setFraming] = useState(false);
  const [saving, setSaving] = useState(false);
  const [closing, setClosing] = useState(false);
  const [error, setError] = useState('');

  const framingActiveRef = useRef(false);
  const activeFrameIdRef = useRef<string | null>(null);
  const pendingFrameCandidateRef = useRef<{
    sizeMm: number;
    offset: [number, number];
    scale: [number, number];
  } | null>(null);
  const framePushInFlightRef = useRef(false);

  const selectedSource = useMemo(
    () => galvo?.sources.find((src) => src.id === sourceId) ?? galvo?.sources[0],
    [galvo?.sources, sourceId],
  );
  const supportsPulseWidth = Boolean(
    selectedSource &&
      (selectedSource.adjustable_pulse_width || (selectedSource.pulse_widths_ns?.length ?? 0) > 0),
  );

  const isConnected = sessionState === 'ready' || sessionState === 'running' || sessionState === 'paused';
  const isActiveProfile = activeProfileId === null || activeProfileId === profile.id;
  const isJobActive =
    jobProgress?.state === 'preparing' ||
    jobProgress?.state === 'ready_to_run' ||
    jobProgress?.state === 'running' ||
    jobProgress?.state === 'paused';
  const isIdle =
    sessionState === 'ready' &&
    (!machineStatus || machineStatus.run_state === 'idle' || machineStatus.run_state === 'unknown') &&
    !isJobActive;
  const rotaryBlocked = profile.rotary_enabled === true;
  const canOperateLaser = isConnected && isActiveProfile && !rotaryBlocked;
  const canStartAction = canOperateLaser && isIdle;

  const stopFramingCleanly = useCallback(async () => {
    pendingFrameCandidateRef.current = null;
    if (!framingActiveRef.current) return;
    framingActiveRef.current = false;
    const frameId = activeFrameIdRef.current;
    activeFrameIdRef.current = null;
    setFraming(false);
    try {
      if (jcz && !bsl) {
        if (frameId) {
          await finishFraming(frameId);
        }
        await machineService.cancelJob();
      } else {
        await emergencyStop(t('panels.machine.laser.framing_stopped'));
      }
    } catch {
      // Fallback to emergency stop if the fast stop path reported already-idle.
      if (jcz && !bsl) {
        try {
          await emergencyStop(t('panels.machine.laser.framing_stopped'));
        } catch {
          // Ignore if already disconnected or idle.
        }
      }
    }
  }, [bsl, emergencyStop, finishFraming, jcz, t]);

  // Always stop active framing if the wizard unmounts abruptly.
  useEffect(() => {
    return () => {
      if (framingActiveRef.current) {
        void stopFramingCleanly();
      }
    };
  }, [stopFramingCleanly]);

  const flushFrameUpdates = useCallback(async () => {
    if (framePushInFlightRef.current) return;
    framePushInFlightRef.current = true;
    try {
      while (pendingFrameCandidateRef.current) {
        const next = pendingFrameCandidateRef.current;
        pendingFrameCandidateRef.current = null;
        try {
          const progress = await machineService.galvoFrameRedDotTestSquare(
            next.sizeMm,
            next.offset,
            next.scale,
          );
          framingActiveRef.current = true;
          activeFrameIdRef.current = progress?.continuous_frame?.id ?? activeFrameIdRef.current;
          setFraming(true);
          setError('');
        } catch (err) {
          setError(localizeBackendMessage(backendErrorMessage(err)));
        }
      }
    } finally {
      framePushInFlightRef.current = false;
    }
  }, []);

  const pushFrameCandidate = useCallback(
    (nextSizeMm: number, nextOffset: [number, number], nextScale: [number, number]) => {
      pendingFrameCandidateRef.current = {
        sizeMm: nextSizeMm,
        offset: nextOffset,
        scale: nextScale,
      };
      void flushFrameUpdates();
    },
    [flushFrameUpdates],
  );

  // Automatically start continuous red-dot framing when entering Step 3.
  useEffect(() => {
    if (step !== 3) return;
    if (!canOperateLaser || framingActiveRef.current) return;
    pushFrameCandidate(sizeMm, [offsetX, offsetY], [scaleX, scaleY]);
  }, [step, canOperateLaser, sizeMm, offsetX, offsetY, scaleX, scaleY, pushFrameCandidate]);

  if (!galvo) return null;

  const handleSourceChange = (nextId: string) => {
    setSourceId(nextId);
    const nextSource = galvo.sources.find((src) => src.id === nextId);
    const defaults = safeDefaultsForSource(nextSource);
    setSpeedMmS(defaults.speedMmS);
    setPowerPct(defaults.powerPct);
    setFrequencyKhz(defaults.frequencyKhz);
    setPulseWidthNs(defaults.pulseWidthNs);
  };

  const handleBurnTestSquare = async () => {
    if (burning || !canStartAction) return;
    setBurning(true);
    setError('');
    try {
      await machineService.galvoBurnRedDotTestSquare({
        sizeMm,
        speedMmS,
        powerPct,
        frequencyKhz,
        pulseWidthNs: supportsPulseWidth ? pulseWidthNs : null,
        sourceId: selectedSource?.id ?? null,
      });
      setBurned(true);
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBurning(false);
    }
  };

  const updatePointerCandidate = (
    nextX: number,
    nextY: number,
    nextScaleX: number,
    nextScaleY: number,
  ) => {
    const cx = clampOffset(nextX);
    const cy = clampOffset(nextY);
    const sx = clampScale(nextScaleX);
    const sy = clampScale(nextScaleY);
    setOffsetX(cx);
    setOffsetY(cy);
    setScaleX(sx);
    setScaleY(sy);
    if (canOperateLaser) {
      pushFrameCandidate(sizeMm, [cx, cy], [sx, sy]);
    }
  };

  const handleNudgeOffset = (dx: number, dy: number) => {
    const delta = offsetStep === '1' ? 1.0 : 0.1;
    updatePointerCandidate(offsetX + dx * delta, offsetY + dy * delta, scaleX, scaleY);
  };

  const handleNudgeScale = (axis: 'x' | 'y', direction: 1 | -1) => {
    const delta = scaleStep === '1' ? 1.0 : 0.2;
    if (axis === 'x') {
      updatePointerCandidate(offsetX, offsetY, scaleX + direction * delta, scaleY);
    } else {
      updatePointerCandidate(offsetX, offsetY, scaleX, scaleY + direction * delta);
    }
  };

  const handleCancelOrClose = async () => {
    if (closing || saving) return;
    if (!framingActiveRef.current) {
      pendingFrameCandidateRef.current = null;
      onClose();
      return;
    }
    setClosing(true);
    try {
      await stopFramingCleanly();
    } finally {
      setClosing(false);
      onClose();
    }
  };

  const handleSave = async () => {
    if (saving || closing) return;
    setSaving(true);
    setError('');
    try {
      await stopFramingCleanly();
      await machineService.setGalvoPointer(profile.id, [offsetX, offsetY], [scaleX, scaleY]);
      await loadProfiles();
      onSaved?.();
      onClose();
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setSaving(false);
    }
  };

  const sourceOptions: SelectOption[] = galvo.sources.map((src) => ({
    value: src.id,
    label: src.name ?? src.id,
  }));

  const stepLabels: readonly { id: WizardStep; label: string }[] = [
    { id: 1, label: t('dialog.galvo_red_dot_wizard.step_setup') },
    { id: 2, label: t('dialog.galvo_red_dot_wizard.step_burn') },
    { id: 3, label: t('dialog.galvo_red_dot_wizard.step_align') },
    { id: 4, label: t('dialog.galvo_red_dot_wizard.step_save') },
  ];

  const offsetStepNumber = offsetStep === '1' ? 1 : 0.1;
  const scaleStepNumber = scaleStep === '1' ? 1 : 0.2;

  const statusNotice = !isConnected
    ? t('dialog.galvo_red_dot_wizard.connect_required')
    : !isActiveProfile
      ? t('dialog.galvo_red_dot_wizard.activate_profile_required')
      : rotaryBlocked
        ? t('dialog.galvo_red_dot_wizard.rotary_blocked')
        : !isIdle && !framing
          ? t('dialog.galvo_red_dot_wizard.idle_required')
          : null;

  const dialog = (
    <MovableResizableDialogFrame
      title={t('dialog.galvo_red_dot_wizard.title')}
      titleId="galvo-red-dot-wizard-title"
      testId="galvo-red-dot-wizard"
      initialWidth={560}
      initialHeight={600}
      minWidth={480}
      minHeight={480}
      onRequestClose={() => void handleCancelOrClose()}
      closeOnBackdropClick
      footer={
        <DialogFooter>
          <DialogButton
            data-testid="red-dot-wizard-cancel"
            disabled={saving || closing}
            onClick={() => void handleCancelOrClose()}
          >
            {t('common.cancel')}
          </DialogButton>
          {step > 1 && (
            <DialogButton
              data-testid="red-dot-wizard-back"
              disabled={burning || saving || closing}
              onClick={async () => {
                setError('');
                if (step === 3) {
                  await stopFramingCleanly();
                }
                setStep((current) => (current > 1 ? ((current - 1) as WizardStep) : current));
              }}
            >
              {t('dialog.galvo_red_dot_wizard.back')}
            </DialogButton>
          )}
          {step === 1 && (
            <DialogButton
              tone="primary"
              data-testid="red-dot-wizard-next"
              disabled={sizeMm < MIN_SQUARE_MM || sizeMm > maxSquareMm}
              onClick={() => {
                setError('');
                setStep(2);
              }}
            >
              {t('dialog.galvo_red_dot_wizard.next')}
            </DialogButton>
          )}
          {step === 2 && (
            <DialogButton
              tone="primary"
              data-testid="red-dot-wizard-next"
              disabled={burning || !burned}
              onClick={() => {
                setError('');
                setStep(3);
              }}
            >
              {t('dialog.galvo_red_dot_wizard.next')}
            </DialogButton>
          )}
          {step === 3 && (
            <DialogButton
              tone="primary"
              data-testid="red-dot-wizard-next"
              onClick={() => {
                setError('');
                setStep(4);
              }}
            >
              {t('dialog.galvo_red_dot_wizard.next')}
            </DialogButton>
          )}
          {step === 4 && (
            <DialogButton
              tone="primary"
              data-testid="red-dot-wizard-save"
              disabled={saving || closing}
              onClick={() => void handleSave()}
            >
              {saving ? t('dialog.galvo_red_dot_wizard.saving') : t('dialog.galvo_red_dot_wizard.save_calibration')}
            </DialogButton>
          )}
        </DialogFooter>
      }
    >
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3 text-label text-bb-text">
        {/* Stepper header */}
        <ol
          className="grid grid-cols-4 gap-1.5"
          aria-label={t('dialog.galvo_red_dot_wizard.steps_label')}
          data-testid="red-dot-wizard-steps"
        >
          {stepLabels.map((item) => {
            const active = item.id === step;
            const complete = item.id < step;
            return (
              <li
                key={item.id}
                aria-current={active ? 'step' : undefined}
                className={`flex items-center gap-1.5 rounded-bb-control border px-2 py-1.5 text-hint ${
                  active
                    ? 'border-bb-accent bg-bb-surface-alt font-semibold text-bb-text'
                    : complete
                      ? 'border-bb-border bg-bb-surface text-bb-text'
                      : 'border-bb-border bg-bb-surface text-bb-text-muted'
                }`}
              >
                <span className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border border-bb-border text-hint tabular-nums">
                  {complete ? <Check size={10} aria-hidden /> : item.id}
                </span>
                <span className="truncate">{item.label}</span>
              </li>
            );
          })}
        </ol>

        {statusNotice && (
          <MachineStateBanner
            tone="paused"
            testId="red-dot-wizard-status-notice"
            icon={<TriangleAlert size={16} />}
            title={statusNotice}
          />
        )}

        {step === 1 && (
          <div className="space-y-3" data-testid="red-dot-wizard-step-1">
            <MachineStateBanner
              tone="paused"
              testId="red-dot-wizard-safety-banner"
              icon={<TriangleAlert size={16} />}
              title={t('dialog.galvo_red_dot_wizard.safety_eyewear')}
            />
            <p className="m-0 text-hint text-bb-text-muted">
              {t('dialog.galvo_red_dot_wizard.setup_description')}
            </p>
            <div className="space-y-1.5">
              <NumberInput
                testId="red-dot-size-input"
                label={t('dialog.galvo_red_dot_wizard.square_size_mm')}
                value={sizeMm}
                min={MIN_SQUARE_MM}
                max={maxSquareMm}
                step={1}
                commit="blur"
                onChange={(value) => {
                  const clamped = Math.min(maxSquareMm, Math.max(MIN_SQUARE_MM, value));
                  setSizeMm(round2(clamped));
                }}
              />
              {sourceOptions.length > 1 && (
                <Select
                  testId="red-dot-source-select"
                  label={t('dialog.galvo_red_dot_wizard.laser_source')}
                  value={selectedSource?.id ?? ''}
                  options={sourceOptions}
                  onChange={handleSourceChange}
                />
              )}
              <NumberInput
                testId="red-dot-speed-input"
                label={t('dialog.galvo_red_dot_wizard.test_speed_mm_s')}
                value={speedMmS}
                min={1}
                max={10000}
                step={50}
                commit="blur"
                onChange={(value) => setSpeedMmS(Math.min(10000, Math.max(1, value)))}
              />
              <NumberInput
                testId="red-dot-power-input"
                label={t('dialog.galvo_red_dot_wizard.test_power_pct')}
                value={powerPct}
                min={1}
                max={Math.min(100, selectedSource?.max_power_percent ?? 100)}
                step={1}
                commit="blur"
                onChange={(value) =>
                  setPowerPct(
                    Math.min(Math.min(100, selectedSource?.max_power_percent ?? 100), Math.max(1, value)),
                  )
                }
              />
              <NumberInput
                testId="red-dot-frequency-input"
                label={t('dialog.galvo_red_dot_wizard.test_frequency_khz')}
                value={frequencyKhz}
                min={selectedSource?.frequency_khz_min ?? 1}
                max={selectedSource?.frequency_khz_max ?? 4000}
                step={1}
                commit="blur"
                onChange={(value) => {
                  const minF = selectedSource?.frequency_khz_min ?? 1;
                  const maxF = selectedSource?.frequency_khz_max ?? 4000;
                  setFrequencyKhz(Math.min(maxF, Math.max(minF, value)));
                }}
              />
              {supportsPulseWidth && (
                <NumberInput
                  testId="red-dot-pulse-width-input"
                  label={t('dialog.galvo_red_dot_wizard.test_pulse_width_ns')}
                  value={pulseWidthNs ?? 60}
                  min={1}
                  max={10000}
                  step={10}
                  commit="blur"
                  onChange={(value) => setPulseWidthNs(Math.max(1, Math.round(value)))}
                />
              )}
            </div>
          </div>
        )}

        {step === 2 && (
          <div className="space-y-3" data-testid="red-dot-wizard-step-2">
            <MachineStateBanner
              tone="paused"
              icon={<TriangleAlert size={16} />}
              title={t('dialog.galvo_red_dot_wizard.safety_eyewear')}
            />
            <p className="m-0 text-bb-text">
              {t('dialog.galvo_red_dot_wizard.burn_instructions', { size: sizeMm })}
            </p>
            <div className="flex flex-wrap items-center gap-2 rounded-bb-control border border-bb-border bg-bb-surface-alt p-3">
              <DialogButton
                tone="primary"
                data-testid="red-dot-burn-button"
                disabled={burning || !canStartAction}
                onClick={() => void handleBurnTestSquare()}
              >
                <span className="inline-flex items-center gap-1.5">
                  <Flame size={14} aria-hidden />
                  {burning
                    ? t('dialog.galvo_red_dot_wizard.burning')
                    : t('dialog.galvo_red_dot_wizard.burn_square')}
                </span>
              </DialogButton>
              <DialogButton
                data-testid="red-dot-skip-burn-button"
                disabled={burning}
                onClick={() => {
                  setError('');
                  setStep(3);
                }}
              >
                {t('dialog.galvo_red_dot_wizard.skip_already_burned')}
              </DialogButton>
            </div>
            {burned && (
              <p role="status" data-testid="red-dot-burn-complete" className="m-0 text-label text-bb-text-muted">
                {t('dialog.galvo_red_dot_wizard.burn_complete_hint')}
              </p>
            )}
          </div>
        )}

        {step === 3 && (
          <div className="space-y-3" data-testid="red-dot-wizard-step-3">
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-bb-control border border-bb-border bg-bb-surface-alt px-2.5 py-2">
              <span className="inline-flex items-center gap-1.5 font-medium text-bb-text">
                <Crosshair size={14} aria-hidden />
                {framing
                  ? t('dialog.galvo_red_dot_wizard.framing_active')
                  : t('dialog.galvo_red_dot_wizard.framing_idle')}
              </span>
              <div className="flex items-center gap-1.5">
                {!framing && (
                  <DialogButton
                    data-testid="red-dot-restart-frame-button"
                    disabled={!canOperateLaser}
                    onClick={() => pushFrameCandidate(sizeMm, [offsetX, offsetY], [scaleX, scaleY])}
                  >
                    <span className="inline-flex items-center gap-1">
                      <Scan size={13} aria-hidden />
                      {t('dialog.galvo_red_dot_wizard.start_frame')}
                    </span>
                  </DialogButton>
                )}
                <DialogButton
                  data-testid="red-dot-reset-candidate-button"
                  onClick={() => updatePointerCandidate(0, 0, 100, 100)}
                >
                  <span className="inline-flex items-center gap-1">
                    <RotateCcw size={13} aria-hidden />
                    {t('dialog.device_settings.galvo_pointer_reset')}
                  </span>
                </DialogButton>
              </div>
            </div>

            <p className="m-0 text-hint text-bb-text-muted">
              {t('dialog.galvo_red_dot_wizard.align_instructions')}
            </p>

            {/* Position offset nudge pad + numeric fields */}
            <div className="space-y-2 rounded-bb-control border border-bb-border p-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-medium text-bb-text">
                  {t('dialog.galvo_red_dot_wizard.offset_section')}
                </span>
                <div data-testid="offset-step-toggle">
                  <SegmentedControl
                    label={t('dialog.galvo_red_dot_wizard.offset_step')}
                    value={offsetStep}
                    onChange={setOffsetStep}
                    options={[
                      { value: '0.1', label: t('dialog.galvo_red_dot_wizard.step_fine_mm') },
                      { value: '1', label: t('dialog.galvo_red_dot_wizard.step_coarse_mm') },
                    ]}
                  />
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="flex flex-col items-center justify-center gap-1.5">
                  <DialogButton
                    data-testid="nudge-offset-y-plus"
                    aria-label={t('dialog.galvo_red_dot_wizard.nudge_up', { step: offsetStepNumber })}
                    onClick={() => handleNudgeOffset(0, 1)}
                  >
                    <span className="inline-flex items-center gap-1 tabular-nums">
                      <ArrowUp size={13} aria-hidden />
                      {`+Y ${offsetStepNumber}`}
                    </span>
                  </DialogButton>
                  <div className="flex items-center gap-1.5">
                    <DialogButton
                      data-testid="nudge-offset-x-minus"
                      aria-label={t('dialog.galvo_red_dot_wizard.nudge_left', { step: offsetStepNumber })}
                      onClick={() => handleNudgeOffset(-1, 0)}
                    >
                      <span className="inline-flex items-center gap-1 tabular-nums">
                        <ArrowLeft size={13} aria-hidden />
                        {`-X ${offsetStepNumber}`}
                      </span>
                    </DialogButton>
                    <DialogButton
                      data-testid="nudge-offset-x-plus"
                      aria-label={t('dialog.galvo_red_dot_wizard.nudge_right', { step: offsetStepNumber })}
                      onClick={() => handleNudgeOffset(1, 0)}
                    >
                      <span className="inline-flex items-center gap-1 tabular-nums">
                        {`+X ${offsetStepNumber}`}
                        <ArrowRight size={13} aria-hidden />
                      </span>
                    </DialogButton>
                  </div>
                  <DialogButton
                    data-testid="nudge-offset-y-minus"
                    aria-label={t('dialog.galvo_red_dot_wizard.nudge_down', { step: offsetStepNumber })}
                    onClick={() => handleNudgeOffset(0, -1)}
                  >
                    <span className="inline-flex items-center gap-1 tabular-nums">
                      <ArrowDown size={13} aria-hidden />
                      {`-Y ${offsetStepNumber}`}
                    </span>
                  </DialogButton>
                </div>

                <div className="space-y-1.5">
                  <NumberInput
                    testId="red-dot-offset-x-input"
                    label={t('dialog.device_settings.galvo_pointer_offset_x')}
                    value={offsetX}
                    min={-POINTER_OFFSET_LIMIT_MM}
                    max={POINTER_OFFSET_LIMIT_MM}
                    step={0.1}
                    commit="blur"
                    onChange={(value) => updatePointerCandidate(value, offsetY, scaleX, scaleY)}
                  />
                  <NumberInput
                    testId="red-dot-offset-y-input"
                    label={t('dialog.device_settings.galvo_pointer_offset_y')}
                    value={offsetY}
                    min={-POINTER_OFFSET_LIMIT_MM}
                    max={POINTER_OFFSET_LIMIT_MM}
                    step={0.1}
                    commit="blur"
                    onChange={(value) => updatePointerCandidate(offsetX, value, scaleX, scaleY)}
                  />
                </div>
              </div>
            </div>

            {/* Scale nudge controls + numeric fields */}
            <div className="space-y-2 rounded-bb-control border border-bb-border p-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-medium text-bb-text">
                  {t('dialog.galvo_red_dot_wizard.scale_section')}
                </span>
                <div data-testid="scale-step-toggle">
                  <SegmentedControl
                    label={t('dialog.galvo_red_dot_wizard.scale_step')}
                    value={scaleStep}
                    onChange={setScaleStep}
                    options={[
                      { value: '0.2', label: t('dialog.galvo_red_dot_wizard.step_fine_pct') },
                      { value: '1', label: t('dialog.galvo_red_dot_wizard.step_coarse_pct') },
                    ]}
                  />
                </div>
              </div>

              <div className="space-y-1.5">
                <div className="flex flex-wrap items-center gap-2">
                  <div className="min-w-[180px] flex-1">
                    <NumberInput
                      testId="red-dot-scale-x-input"
                      label={t('dialog.device_settings.galvo_pointer_scale_x')}
                      value={scaleX}
                      min={POINTER_SCALE_MIN_PCT}
                      max={POINTER_SCALE_MAX_PCT}
                      step={0.1}
                      commit="blur"
                      onChange={(value) => updatePointerCandidate(offsetX, offsetY, value, scaleY)}
                    />
                  </div>
                  <div className="flex items-center gap-1">
                    <DialogButton
                      data-testid="nudge-scale-x-minus"
                      aria-label={t('dialog.galvo_red_dot_wizard.decrease_scale_x', { step: scaleStepNumber })}
                      onClick={() => handleNudgeScale(SCALE_AXIS_X, -1)}
                    >
                      {`-${scaleStepNumber}%`}
                    </DialogButton>
                    <DialogButton
                      data-testid="nudge-scale-x-plus"
                      aria-label={t('dialog.galvo_red_dot_wizard.increase_scale_x', { step: scaleStepNumber })}
                      onClick={() => handleNudgeScale(SCALE_AXIS_X, 1)}
                    >
                      {`+${scaleStepNumber}%`}
                    </DialogButton>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <div className="min-w-[180px] flex-1">
                    <NumberInput
                      testId="red-dot-scale-y-input"
                      label={t('dialog.device_settings.galvo_pointer_scale_y')}
                      value={scaleY}
                      min={POINTER_SCALE_MIN_PCT}
                      max={POINTER_SCALE_MAX_PCT}
                      step={0.1}
                      commit="blur"
                      onChange={(value) => updatePointerCandidate(offsetX, offsetY, scaleX, value)}
                    />
                  </div>
                  <div className="flex items-center gap-1">
                    <DialogButton
                      data-testid="nudge-scale-y-minus"
                      aria-label={t('dialog.galvo_red_dot_wizard.decrease_scale_y', { step: scaleStepNumber })}
                      onClick={() => handleNudgeScale(SCALE_AXIS_Y, -1)}
                    >
                      {`-${scaleStepNumber}%`}
                    </DialogButton>
                    <DialogButton
                      data-testid="nudge-scale-y-plus"
                      aria-label={t('dialog.galvo_red_dot_wizard.increase_scale_y', { step: scaleStepNumber })}
                      onClick={() => handleNudgeScale(SCALE_AXIS_Y, 1)}
                    >
                      {`+${scaleStepNumber}%`}
                    </DialogButton>
                  </div>
                </div>
              </div>
            </div>
          </div>
        )}

        {step === 4 && (
          <div className="space-y-3" data-testid="red-dot-wizard-step-4">
            <p className="m-0 text-bb-text">
              {t('dialog.galvo_red_dot_wizard.save_instructions')}
            </p>
            <dl className="grid grid-cols-2 gap-2 rounded-bb-control border border-bb-border bg-bb-surface-alt p-3 tabular-nums">
              <dt className="text-bb-text-muted">{t('dialog.device_settings.galvo_pointer_offset_x')}</dt>
              <dd className="m-0 text-right font-semibold text-bb-text" data-testid="red-dot-summary-offset-x">
                {`${offsetX} mm`}
              </dd>
              <dt className="text-bb-text-muted">{t('dialog.device_settings.galvo_pointer_offset_y')}</dt>
              <dd className="m-0 text-right font-semibold text-bb-text" data-testid="red-dot-summary-offset-y">
                {`${offsetY} mm`}
              </dd>
              <dt className="text-bb-text-muted">{t('dialog.device_settings.galvo_pointer_scale_x')}</dt>
              <dd className="m-0 text-right font-semibold text-bb-text" data-testid="red-dot-summary-scale-x">
                {`${scaleX}%`}
              </dd>
              <dt className="text-bb-text-muted">{t('dialog.device_settings.galvo_pointer_scale_y')}</dt>
              <dd className="m-0 text-right font-semibold text-bb-text" data-testid="red-dot-summary-scale-y">
                {`${scaleY}%`}
              </dd>
            </dl>
          </div>
        )}

        {error && (
          <p role="alert" data-testid="red-dot-wizard-error" className="m-0 text-label text-bb-warning-fg">
            {error}
          </p>
        )}
      </div>
    </MovableResizableDialogFrame>
  );

  return createPortal(dialog, document.body);
}
