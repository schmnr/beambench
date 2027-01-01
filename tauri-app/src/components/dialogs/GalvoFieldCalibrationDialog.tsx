import { gridLines, manualCorrection, terms, zeroAxis } from '../../services/manualFieldCorrection';
import { hasUvSource } from '../../utils/galvoSource';
import { draftControls } from '../../commands/dialogControl';
import { useCalibrationFrame } from '../../hooks/useCalibrationFrame';
import { open, save } from '@tauri-apps/plugin-dialog';
import { useEffect, useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { Flame, Scan, Square } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import {
  galvoFieldCalService,
  type FieldCalPaper,
  type FieldCalPhotoAnalysis,
  type FieldCalRulerLengths,
  type FieldCalSheetPlan,
  type FieldCalSolveResult,
} from '../../services/galvoFieldCalService';
import { useMachineStore } from '../../stores/machineStore';
import type { GalvoProfileSettings } from '../../types/machine';
import {
  DIALOG_TONE,
  DialogButton,
  DialogNotice,
  DialogSection,
  DialogTabs,
} from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { NumberInput } from '../shared/NumberInput';
import { Select, type SelectOption } from '../shared/Select';
import { Toggle } from '../shared/Toggle';

type GalvoSource = GalvoProfileSettings['sources'][number];

const INITIAL_WIDTH = 680;
const INITIAL_HEIGHT = 680;
const MIN_WIDTH = 520;
const MIN_HEIGHT = 420;
const TAB_ID_PREFIX = 'galvo-field-cal';
const MIN_GRID_SIZE_MM = 20;
const MAX_GRID_FIELD_FRACTION = 0.95;

const STEP_SHEET = 'sheet' as const;
const STEP_MEASURE = 'measure' as const;
const STEP_EXPORT = 'export' as const;
type WizardStep = typeof STEP_SHEET | typeof STEP_MEASURE | typeof STEP_EXPORT;

const MODE_PHOTO = 'photo' as const;
const MODE_RULER = 'ruler' as const;
const MODE_MANUAL = 'manual' as const;
type MeasureMode = typeof MODE_PHOTO | typeof MODE_RULER | typeof MODE_MANUAL;

const PAPER_A4: FieldCalPaper = 'a4';
const PAPER_LETTER: FieldCalPaper = 'letter';
const PAPER_A3: FieldCalPaper = 'a3';
const PAPER_TABLOID: FieldCalPaper = 'tabloid';

export interface GalvoFieldCalibrationDialogProps {
  onClose: () => void;
  initialFieldWidthMm?: number;
  initialFieldHeightMm?: number;
  swapXy?: boolean;
  flipX?: boolean;
  flipY?: boolean;
  onJczCorSaved?: (path: string) => void;
  onBslLensMapSaved?: (path: string) => void;
}

function formatErr(error: unknown): string {
  return localizeBackendMessage(backendErrorMessage(error));
}

function round1(value: number): number {
  return Math.round(value * 10) / 10;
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
  const baseSpeed =
    source.kind === 'co2' || source.kind === 'diode' ? 500 : source.kind === 'uv' ? 800 : 1000;
  const basePower = source.kind === 'co2' ? 15 : source.kind === 'uv' ? 25 : 20;
  const freqMin = source.frequency_khz_min ?? 20;
  const freqMax = source.frequency_khz_max ?? 100;
  const defaultFreq = Math.min(freqMax, Math.max(freqMin, source.default_frequency_khz ?? 40));
  const supportsPw =
    Boolean(source.adjustable_pulse_width) || (source.pulse_widths_ns?.length ?? 0) > 0;
  const defaultPw = supportsPw ? (source.pulse_widths_ns?.[0] ?? 60) : null;
  return {
    speedMmS: baseSpeed,
    powerPct: Math.min(maxPower, basePower),
    frequencyKhz: defaultFreq,
    pulseWidthNs: defaultPw,
  };
}

export function GalvoFieldCalibrationDialog({
  onClose,
  initialFieldWidthMm = 110,
  initialFieldHeightMm = 110,
  swapXy = false,
  flipX = false,
  flipY = false,
  onJczCorSaved,
  onBslLensMapSaved,
}: GalvoFieldCalibrationDialogProps) {
  const { t } = useTranslation();
  const sessionState = useMachineStore((s) => s.sessionState);
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const jobProgress = useMachineStore((s) => s.jobProgress);

  const activeProfile = useMemo(
    () => (activeProfileId ? (profiles ?? []).find((p) => p.id === activeProfileId) ?? null : null),
    [activeProfileId, profiles],
  );
  const activeGalvo = activeProfile?.galvo ?? null;
  const [step, setStep] = useState<WizardStep>(STEP_SHEET);
  const [paper, setPaper] = useState<FieldCalPaper>(PAPER_A4);
  const [fieldWidthMm, setFieldWidthMm] = useState<number>(
    initialFieldWidthMm > 20 ? initialFieldWidthMm : 110,
  );
  const [fieldHeightMm, setFieldHeightMm] = useState<number>(
    initialFieldHeightMm > 20 ? initialFieldHeightMm : 110,
  );
  const [plan, setPlan] = useState<FieldCalSheetPlan | null>(null);
  const [measureMode, setMeasureMode] = useState<MeasureMode>(MODE_PHOTO);
  const [axes, setAxes] = useState({ X: zeroAxis, Y: zeroAxis });
  const manual = manualCorrection(fieldWidthMm, fieldHeightMm, axes.X, axes.Y);
  const [scanMode, setScanMode] = useState(false);
  const [scanDpi, setScanDpi] = useState(300);
  const [photoAnalysis, setPhotoAnalysis] = useState<FieldCalPhotoAnalysis | null>(null);
  const [topMm, setTopMm] = useState(0);
  const [leftMm, setLeftMm] = useState(0);
  const [ruler, setRuler] = useState<FieldCalRulerLengths>({
    top: 0,
    right: 0,
    bottom: 0,
    left: 0,
    down: 0,
    up: 0,
  });
  const [solved, setSolved] = useState<FieldCalSolveResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [statusMessage, setStatusMessage] = useState('');

  // Direct Frame & Burn Test Grid state
  const maxGridSizeMm = useMemo(() => {
    const activeW = activeGalvo?.field_width_mm ?? fieldWidthMm;
    const activeH = activeGalvo?.field_height_mm ?? fieldHeightMm;
    const effectiveMin = Math.min(fieldWidthMm, fieldHeightMm, activeW, activeH);
    const limit = Math.floor(effectiveMin * MAX_GRID_FIELD_FRACTION * 10) / 10;
    return Math.max(MIN_GRID_SIZE_MM, limit);
  }, [activeGalvo?.field_height_mm, activeGalvo?.field_width_mm, fieldHeightMm, fieldWidthMm]);

  const uvFrameBlocked = hasUvSource(activeGalvo);
  const initialSource = activeGalvo?.sources[0];
  const initialBurnDefaults = useMemo(() => safeDefaultsForSource(initialSource), [initialSource]);

  const [gridSizeMm, setGridSizeMm] = useState<number>(() =>
    Math.min(maxGridSizeMm, Math.max(MIN_GRID_SIZE_MM, round1(Math.min(fieldWidthMm, fieldHeightMm) * 0.9))),
  );
  const [sourceId, setSourceId] = useState<string>(() => initialSource?.id ?? '');
  const [speedMmS, setSpeedMmS] = useState<number>(() => initialBurnDefaults.speedMmS);
  const [powerPct, setPowerPct] = useState<number>(() => initialBurnDefaults.powerPct);
  const [frequencyKhz, setFrequencyKhz] = useState<number>(() => initialBurnDefaults.frequencyKhz);
  const [pulseWidthNs, setPulseWidthNs] = useState<number | null>(
    () => initialBurnDefaults.pulseWidthNs,
  );
  const { framing, start: startFrame, stop: stopFramingCleanly } = useCalibrationFrame();
  const [framingBusy, setFramingBusy] = useState(false);
  const [burning, setBurning] = useState(false);


  const selectedSource = useMemo(
    () => activeGalvo?.sources.find((src) => src.id === sourceId) ?? activeGalvo?.sources[0],
    [activeGalvo?.sources, sourceId],
  );
  const supportsPulseWidth = Boolean(
    selectedSource &&
      (selectedSource.adjustable_pulse_width || (selectedSource.pulse_widths_ns?.length ?? 0) > 0),
  );
  const sourceOptions: SelectOption[] = useMemo(
    () =>
      (activeGalvo?.sources ?? []).map((src) => ({
        value: src.id,
        label: src.name ?? src.id,
      })),
    [activeGalvo?.sources],
  );

  const isConnected =
    (sessionState === 'ready' || sessionState === 'running' || sessionState === 'paused') &&
    Boolean(activeGalvo);
  const isJobActive =
    jobProgress?.state === 'preparing' ||
    jobProgress?.state === 'ready_to_run' ||
    jobProgress?.state === 'running' ||
    jobProgress?.state === 'paused';
  const isIdle =
    sessionState === 'ready' &&
    (!machineStatus || machineStatus.run_state === 'idle' || machineStatus.run_state === 'unknown') &&
    !isJobActive;
  const rotaryBlocked = activeProfile?.rotary_enabled === true;
  const canDirectOperate = isConnected && !rotaryBlocked && isIdle && !busy && !burning;

  // Sync gridSizeMm when plan updates so it matches the dialog's target size.
  useEffect(() => {
    if (!plan) return;
    const nominal = Math.min(plan.expectedTopMm, plan.expectedLeftMm);
    if (!Number.isFinite(nominal) || nominal <= 0) return;
    const clamped = Math.min(maxGridSizeMm, Math.max(MIN_GRID_SIZE_MM, round1(nominal)));
    setGridSizeMm(clamped);
  }, [plan, maxGridSizeMm]);

  const invalidateSolved = () => {
    setSolved(null);
    setStatusMessage('');
  };

  const handlePaperChange = (next: FieldCalPaper) => {
    if (next === paper) return;
    setPaper(next);
    setPhotoAnalysis(null);
    invalidateSolved();
  };

  const handleFieldWidthChange = (next: number) => {
    if (next === fieldWidthMm) return;
    setFieldWidthMm(next);
    setPhotoAnalysis(null);
    invalidateSolved();
  };

  const handleFieldHeightChange = (next: number) => {
    if (next === fieldHeightMm) return;
    setFieldHeightMm(next);
    setPhotoAnalysis(null);
    invalidateSolved();
  };

  const handleMeasureModeChange = (next: MeasureMode) => {
    if (next === measureMode) return;
    setMeasureMode(next);
    invalidateSolved();
  };

  const handleScanModeChange = (next: boolean) => {
    if (next === scanMode) return;
    setScanMode(next);
    invalidateSolved();
  };

  const handleScanDpiChange = (next: number) => {
    if (next === scanDpi) return;
    setScanDpi(next);
    invalidateSolved();
  };

  const handleTopMmChange = (next: number) => {
    if (next === topMm) return;
    setTopMm(next);
    invalidateSolved();
  };

  const handleLeftMmChange = (next: number) => {
    if (next === leftMm) return;
    setLeftMm(next);
    invalidateSolved();
  };

  const updateRuler = (patch: Partial<FieldCalRulerLengths>) => {
    setRuler((cur) => ({ ...cur, ...patch }));
    invalidateSolved();
  };

  const handleSourceChange = (nextId: string) => {
    setSourceId(nextId);
    const nextSource = activeGalvo?.sources.find((src) => src.id === nextId);
    const defaults = safeDefaultsForSource(nextSource);
    setSpeedMmS(defaults.speedMmS);
    setPowerPct(defaults.powerPct);
    setFrequencyKhz(defaults.frequencyKhz);
    setPulseWidthNs(defaults.pulseWidthNs);
  };

  const handleToggleFrameGrid = async () => {
    if (framingBusy) return;
    setError('');
    setStatusMessage('');
    if (framing) {
      setFramingBusy(true);
      try {
        await stopFramingCleanly();
      } finally {
        setFramingBusy(false);
      }
      return;
    }
    if (uvFrameBlocked || !canDirectOperate) return;
    setFramingBusy(true);
    try {
      await startFrame(() => galvoFieldCalService.frameFieldCalPattern(gridSizeMm));
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setFramingBusy(false);
    }
  };

  const handleBurnGrid = async () => {
    if (burning || framing || !canDirectOperate) return;
    setError('');
    setStatusMessage('');
    setBurning(true);
    try {
      await galvoFieldCalService.burnFieldCalPattern({
        sizeMm: gridSizeMm,
        speedMmS,
        powerPct,
        frequencyKhz,
        pulseWidthNs: supportsPulseWidth ? pulseWidthNs : null,
        sourceId: selectedSource?.id ?? null,
      });
      setStatusMessage(t('dialog.galvo_field_cal.burn_started'));
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBurning(false);
    }
  };

  const handleRequestClose = async () => {
    await stopFramingCleanly();
    onClose();
  };

  const handleTabChange = (nextStep: WizardStep) => {
    if (nextStep !== STEP_SHEET) {
      void stopFramingCleanly();
    }
    setStep(nextStep);
  };

  useEffect(() => {
    let active = true;
    setError('');
    setSolved(null);
    setStatusMessage('');
    setPlan(null);
    void galvoFieldCalService
      .planSheet(paper, fieldWidthMm, fieldHeightMm)
      .then((next) => {
        if (!active) return;
        setPlan(next);
        const top = Number(next.expectedTopMm.toFixed(2));
        const left = Number(next.expectedLeftMm.toFixed(2));
        const diag = Number(next.expectedDiagonalMm.toFixed(2));
        setTopMm(top);
        setLeftMm(left);
        setRuler({ top, right: left, bottom: top, left, down: diag, up: diag });
      })
      .catch((err) => {
        if (!active) return;
        setPlan(null);
        setError(formatErr(err));
      });
    return () => {
      active = false;
    };
  }, [paper, fieldWidthMm, fieldHeightMm]);

  const handleSaveSheetPdf = async () => {
    setError('');
    setStatusMessage('');
    const path = await save({
      defaultPath: `beambench-field-cal-${paper}.pdf`,
      filters: [{ name: t('dialog.galvo_field_cal.save_pdf'), extensions: ['pdf'] }],
    });
    if (!path) return;
    setBusy(true);
    try {
      const saved = await galvoFieldCalService.saveSheetPdf(paper, path);
      setStatusMessage(t('dialog.galvo_field_cal.saved_file', { path: saved }));
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveSheetPng = async () => {
    setError('');
    setStatusMessage('');
    const path = await save({
      defaultPath: `beambench-field-cal-${paper}.png`,
      filters: [{ name: t('dialog.galvo_field_cal.save_png'), extensions: ['png'] }],
    });
    if (!path) return;
    setBusy(true);
    try {
      const saved = await galvoFieldCalService.saveSheetPng(paper, path);
      setStatusMessage(t('dialog.galvo_field_cal.saved_file', { path: saved }));
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveBurnSvg = async () => {
    setError('');
    setStatusMessage('');
    const path = await save({
      defaultPath: `beambench-field-cal-burn-${Math.round(fieldWidthMm)}x${Math.round(fieldHeightMm)}mm.svg`,
      filters: [{ name: t('dialog.galvo_field_cal.save_burn_svg'), extensions: ['svg'] }],
    });
    if (!path) return;
    setBusy(true);
    try {
      const saved = await galvoFieldCalService.saveBurnSvg(
        paper,
        fieldWidthMm,
        fieldHeightMm,
        path,
      );
      setStatusMessage(t('dialog.galvo_field_cal.saved_file', { path: saved }));
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const handleChoosePhoto = async (path?: string) => {
    setError('');
    setStatusMessage('');
    const selected = path ?? await open({
      multiple: false,
      filters: [
        {
          name: t('dialog.galvo_field_cal.mode_photo'),
          extensions: ['jpg', 'jpeg', 'png', 'webp', 'bmp', 'tif', 'tiff'],
        },
      ],
    });
    if (typeof selected !== 'string') return;
    setSolved(null);
    setPhotoAnalysis(null);
    setBusy(true);
    try {
      const result = await galvoFieldCalService.analyzePhoto(
        selected,
        paper,
        fieldWidthMm,
        fieldHeightMm,
        scanMode ? scanDpi : undefined,
      );
      setPhotoAnalysis(result);
      if (result.detectedDpi !== null) {
        setScanDpi(Math.round(result.detectedDpi));
      }
      if (result.detectedPaper && result.detectedPaper !== paper) {
        setPaper(result.detectedPaper);
      }
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSolvePhoto = async () => {
    if (!plan || !photoAnalysis) return;
    setError('');
    setStatusMessage('');
    setSolved(null);
    setBusy(true);
    try {
      const result = await galvoFieldCalService.solveFromPhoto(
        plan.layout,
        photoAnalysis.read,
        photoAnalysis.read.scan ? 0 : topMm,
        photoAnalysis.read.sheet ? undefined : leftMm,
      );
      setSolved(result);
      setStep(STEP_EXPORT);
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSolveRuler = async () => {
    if (!plan) return;
    setError('');
    setStatusMessage('');
    setSolved(null);
    setBusy(true);
    try {
      const result = await galvoFieldCalService.solveFromRuler(plan.layout, ruler);
      setSolved(result);
      setStep(STEP_EXPORT);
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const handleExportJczCor = async () => {
    if (!solved) return;
    setError('');
    setStatusMessage('');
    const fieldMm = Math.max(fieldWidthMm, fieldHeightMm);
    const path = await save({
      defaultPath: `beambench-lens-${Math.round(fieldMm)}mm.cor`,
      filters: [{ name: t('dialog.galvo_field_cal.export_jcz'), extensions: ['cor'] }],
    });
    if (!path) return;
    setBusy(true);
    try {
      const saved = await galvoFieldCalService.exportJczCor(
        solved.correction,
        fieldMm,
        { swapXy, flipX, flipY },
        path,
      );
      setStatusMessage(t('dialog.galvo_field_cal.saved_file', { path: saved }));
      onJczCorSaved?.(saved);
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const manualBlocked = !manual || busy || framing || framingBusy || burning ||
    terms.every(term => axes.X[term] === 0 && axes.Y[term] === 0);
  const handleManual = () => {
    if (!manual || manualBlocked) return;
    setError('');
    setSolved({ correction: { ...manual, date: new Date().toISOString() }, points: [] });
    setStep(STEP_EXPORT);
  };

  const handleExportBslLensMap = async () => {
    if (!solved) return;
    setError('');
    setStatusMessage('');
    const fieldMm = Math.max(fieldWidthMm, fieldHeightMm);
    const path = await save({
      defaultPath: `beambench-bsl-lens-${Math.round(fieldMm)}mm.lens.json`,
      filters: [{ name: t('dialog.galvo_field_cal.export_bsl'), extensions: ['json'] }],
    });
    if (!path) return;
    setBusy(true);
    try {
      const saved = await galvoFieldCalService.exportBslLensMap(
        solved.correction,
        {
          galvo_size_mm: fieldMm,
          swap_xy: swapXy,
          reverse_x: flipX,
          reverse_y: !flipY,
          rotation_deg: 0,
          offset_x_mm: 0,
          offset_y_mm: 0,
        },
        fieldMm,
        path,
      );
      setStatusMessage(t('dialog.galvo_field_cal.saved_file', { path: saved }));
      onBslLensMapSaved?.(saved);
    } catch (err) {
      setError(formatErr(err));
    } finally {
      setBusy(false);
    }
  };

  const tabs = [
    { id: STEP_SHEET, label: t('dialog.galvo_field_cal.step_sheet') },
    { id: STEP_MEASURE, label: t('dialog.galvo_field_cal.step_measure') },
    { id: STEP_EXPORT, label: t('dialog.galvo_field_cal.step_export') },
  ];

  const totalDots = plan ? plan.layout.n * plan.layout.n : 0;

  const directBurnBlocker = !isConnected
    ? t('dialog.galvo_field_cal.connect_required')
    : rotaryBlocked
      ? t('dialog.galvo_field_cal.rotary_blocked')
      : !isIdle && !framing
        ? t('dialog.galvo_field_cal.busy_required')
        : null;

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...draftControls(
          { step, paper, fieldWidthMm, fieldHeightMm, measureMode, scanMode, scanDpi, topMm, leftMm,
            ...ruler, photoPath: '', busy, error, statusMessage, solved, framing, burning },
          busy || framing || framingBusy || burning ? {} : {
            step: handleTabChange, paper: handlePaperChange, fieldWidthMm: handleFieldWidthChange,
            fieldHeightMm: handleFieldHeightChange, measureMode: handleMeasureModeChange,
            scanMode: handleScanModeChange, scanDpi: handleScanDpiChange,
            topMm: handleTopMmChange, leftMm: handleLeftMmChange, photoPath: handleChoosePhoto,
            top: top => updateRuler({ top }), right: right => updateRuler({ right }),
            bottom: bottom => updateRuler({ bottom }), left: left => updateRuler({ left }),
            down: down => updateRuler({ down }), up: up => updateRuler({ up }),
          }, undefined, {
            step: [STEP_SHEET, STEP_MEASURE, STEP_EXPORT], paper: [PAPER_A4, PAPER_LETTER, PAPER_A3, PAPER_TABLOID],
            measureMode: [MODE_PHOTO, MODE_RULER, MODE_MANUAL],
          }),
        actions: busy || framing || framingBusy || burning || (!plan && measureMode !== MODE_MANUAL) ? {} : {
          solve: measureMode === MODE_MANUAL ? (manualBlocked ? undefined : handleManual) : measureMode === MODE_RULER ? handleSolveRuler : photoAnalysis ? handleSolvePhoto : undefined,
        },
      }}
      title={t('dialog.galvo_field_cal.title')}
      titleId="galvo-field-cal-dialog-title"
      testId="galvo-field-cal-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={() => void handleRequestClose()}
      closeOnBackdropClick
      closeOnEscape
    >
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto px-[18px] py-3 text-label">
        <DialogTabs
          idPrefix={TAB_ID_PREFIX}
          activeTab={step}
          tabs={tabs}
          onChange={(id) => handleTabChange(id as WizardStep)}
        />

        {error && (
          <DialogNotice tone={DIALOG_TONE.error} testId="galvo-field-cal-error">
            {error}
          </DialogNotice>
        )}
        {statusMessage && (
          <DialogNotice tone={DIALOG_TONE.success} testId="galvo-field-cal-status">
            {statusMessage}
          </DialogNotice>
        )}

        {step === STEP_SHEET && (
          <>
            <DialogSection title={t('dialog.galvo_field_cal.step_sheet')}>
              <div className="space-y-3">
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
                  <Select
                    label={t('dialog.galvo_field_cal.paper_size')}
                    value={paper}
                    options={[
                      { value: PAPER_A4, label: t('dialog.galvo_field_cal.paper_a4') },
                      { value: PAPER_LETTER, label: t('dialog.galvo_field_cal.paper_letter') },
                      { value: PAPER_A3, label: t('dialog.galvo_field_cal.paper_a3') },
                      { value: PAPER_TABLOID, label: t('dialog.galvo_field_cal.paper_tabloid') },
                    ]}
                    onChange={(value) => handlePaperChange(value as FieldCalPaper)}
                    testId="galvo-field-cal-paper"
                  />
                  <NumberInput
                    label={t('dialog.galvo_field_cal.field_width')}
                    value={fieldWidthMm}
                    min={20}
                    max={600}
                    step={5}
                    onChange={handleFieldWidthChange}
                    testId="galvo-field-cal-width"
                  />
                  <NumberInput
                    label={t('dialog.galvo_field_cal.field_height')}
                    value={fieldHeightMm}
                    min={20}
                    max={600}
                    step={5}
                    onChange={handleFieldHeightChange}
                    testId="galvo-field-cal-height"
                  />
                </div>

                {plan && (
                  <p className="text-hint text-bb-text-muted" data-testid="galvo-field-cal-summary">
                    {t('dialog.galvo_field_cal.grid_summary', {
                      n: plan.layout.n,
                      top: plan.expectedTopMm.toFixed(1),
                      diag: plan.expectedDiagonalMm.toFixed(1),
                    })}
                  </p>
                )}

                {plan?.shortOfField && (
                  <DialogNotice tone={DIALOG_TONE.warning}>
                    {t('dialog.galvo_field_cal.short_of_field')}
                  </DialogNotice>
                )}

                <div className="flex flex-wrap gap-2">
                  <DialogButton disabled={busy} onClick={() => void handleSaveSheetPdf()}>
                    {t('dialog.galvo_field_cal.save_pdf')}
                  </DialogButton>
                  <DialogButton disabled={busy} onClick={() => void handleSaveSheetPng()}>
                    {t('dialog.galvo_field_cal.save_png')}
                  </DialogButton>
                  <DialogButton disabled={busy} onClick={() => void handleSaveBurnSvg()}>
                    {t('dialog.galvo_field_cal.save_burn_svg')}
                  </DialogButton>
                </div>
              </div>
            </DialogSection>

            <DialogSection title={t('dialog.galvo_field_cal.direct_burn_section')}>
              <div className="space-y-3" data-testid="galvo-field-cal-direct-burn">
                <DialogNotice tone={DIALOG_TONE.warning} testId="galvo-field-cal-safety-notice">
                  {t('dialog.galvo_field_cal.safety_eyewear')}
                </DialogNotice>

                {uvFrameBlocked && (
                  <p role="status" className="text-hint text-bb-text-muted">{t('errors.uv_frame_disabled')}</p>
                )}
                {directBurnBlocker && (
                  <p
                    role="status"
                    className="text-hint text-bb-text-muted"
                    data-testid="galvo-field-cal-machine-status"
                  >
                    {directBurnBlocker}
                  </p>
                )}

                {framing && (
                  <DialogNotice tone={DIALOG_TONE.info} testId="galvo-field-cal-framing-status">
                    {t('dialog.galvo_field_cal.framing_active')}
                  </DialogNotice>
                )}

                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <NumberInput
                    label={t('dialog.galvo_field_cal.grid_size_mm')}
                    value={gridSizeMm}
                    min={MIN_GRID_SIZE_MM}
                    max={maxGridSizeMm}
                    step={1}
                    commit="blur"
                    disabled={framing || burning}
                    onChange={(value) => {
                      const clamped = Math.min(maxGridSizeMm, Math.max(MIN_GRID_SIZE_MM, value));
                      setGridSizeMm(round1(clamped));
                    }}
                    testId="galvo-field-cal-grid-size"
                  />
                  {sourceOptions.length > 1 && (
                    <Select
                      label={t('dialog.galvo_field_cal.laser_source')}
                      value={selectedSource?.id ?? ''}
                      options={sourceOptions}
                      disabled={framing || burning}
                      onChange={handleSourceChange}
                      testId="galvo-field-cal-source"
                    />
                  )}
                  <NumberInput
                    label={t('dialog.galvo_field_cal.test_speed_mm_s')}
                    value={speedMmS}
                    min={1}
                    max={10000}
                    step={50}
                    commit="blur"
                    disabled={framing || burning}
                    onChange={(value) => setSpeedMmS(Math.min(10000, Math.max(1, value)))}
                    testId="galvo-field-cal-speed"
                  />
                  <NumberInput
                    label={t('dialog.galvo_field_cal.test_power_pct')}
                    value={powerPct}
                    min={1}
                    max={Math.min(100, selectedSource?.max_power_percent ?? 100)}
                    step={1}
                    commit="blur"
                    disabled={framing || burning}
                    onChange={(value) =>
                      setPowerPct(
                        Math.min(
                          Math.min(100, selectedSource?.max_power_percent ?? 100),
                          Math.max(1, value),
                        ),
                      )
                    }
                    testId="galvo-field-cal-power"
                  />
                  <NumberInput
                    label={t('dialog.galvo_field_cal.test_frequency_khz')}
                    value={frequencyKhz}
                    min={selectedSource?.frequency_khz_min ?? 1}
                    max={selectedSource?.frequency_khz_max ?? 4000}
                    step={1}
                    commit="blur"
                    disabled={framing || burning}
                    onChange={(value) => {
                      const minF = selectedSource?.frequency_khz_min ?? 1;
                      const maxF = selectedSource?.frequency_khz_max ?? 4000;
                      setFrequencyKhz(Math.min(maxF, Math.max(minF, value)));
                    }}
                    testId="galvo-field-cal-frequency"
                  />
                  {supportsPulseWidth && (
                    <NumberInput
                      label={t('dialog.galvo_field_cal.test_pulse_width_ns')}
                      value={pulseWidthNs ?? 60}
                      min={1}
                      max={10000}
                      step={10}
                      commit="blur"
                      disabled={framing || burning}
                      onChange={(value) => setPulseWidthNs(Math.max(1, Math.round(value)))}
                      testId="galvo-field-cal-pulse-width"
                    />
                  )}
                </div>

                <div className="flex flex-wrap gap-2">
                  <DialogButton
                    disabled={framingBusy || (!framing && (uvFrameBlocked || !canDirectOperate))}
                    onClick={() => void handleToggleFrameGrid()}
                    data-testid="galvo-field-cal-frame-button"
                  >
                    <span className="inline-flex items-center gap-1.5">
                      {framing ? <Square size={14} aria-hidden /> : <Scan size={14} aria-hidden />}
                      {framing
                        ? t('dialog.galvo_field_cal.stop_framing')
                        : t('dialog.galvo_field_cal.frame_grid')}
                    </span>
                  </DialogButton>
                  <DialogButton
                    tone={DIALOG_TONE.primary}
                    disabled={framing || framingBusy || !canDirectOperate}
                    onClick={() => void handleBurnGrid()}
                    data-testid="galvo-field-cal-burn-button"
                  >
                    <span className="inline-flex items-center gap-1.5">
                      <Flame size={14} aria-hidden />
                      {burning
                        ? t('dialog.galvo_field_cal.burning')
                        : t('dialog.galvo_field_cal.burn_grid')}
                    </span>
                  </DialogButton>
                </div>
              </div>
            </DialogSection>
          </>
        )}

        {step === STEP_MEASURE && (
          <DialogSection title={t('dialog.galvo_field_cal.step_measure')}>
            <div className="space-y-3">
              <div className="flex flex-wrap gap-2">
                <DialogButton
                  tone={measureMode === MODE_PHOTO ? DIALOG_TONE.primary : DIALOG_TONE.secondary}
                  onClick={() => handleMeasureModeChange(MODE_PHOTO)}
                  data-testid="galvo-field-cal-mode-photo"
                >
                  {t('dialog.galvo_field_cal.mode_photo')}
                </DialogButton>
                <DialogButton
                  tone={measureMode === MODE_RULER ? DIALOG_TONE.primary : DIALOG_TONE.secondary}
                  onClick={() => handleMeasureModeChange(MODE_RULER)}
                  data-testid="galvo-field-cal-mode-ruler"
                >
                  {t('dialog.galvo_field_cal.mode_ruler')}
                </DialogButton>
                <DialogButton
                  disabled={busy}
                  tone={measureMode === MODE_MANUAL ? DIALOG_TONE.primary : DIALOG_TONE.secondary}
                  onClick={() => handleMeasureModeChange(MODE_MANUAL)}
                  data-testid="galvo-field-cal-mode-manual"
                >
                  {t('dialog.galvo_field_cal.manual')}
                </DialogButton>
              </div>

              {measureMode === MODE_MANUAL ? (
                <div className="space-y-3">
                  <p className="text-label">{t('dialog.galvo_field_cal.manual_help')}</p>
                  {fieldWidthMm === fieldHeightMm && <div className="flex flex-wrap gap-3 items-center">
                    <div className="grid grid-cols-2 gap-2 flex-1 min-w-60">
                      {terms.map(term => (['X', 'Y'] as const).map(axis => (
                        <NumberInput key={axis + term}
                          label={t('dialog.galvo_field_cal.' + term) + ' ' + axis + ' (%)'}
                          testId={'manual-' + axis + '-' + term}
                          value={axes[axis][term]} step={0.1}
                          min={term === 'scale' ? -10 : -5} max={term === 'scale' ? 0 : 5} wrapLabel
                          onChange={value => {
                            if (!Number.isFinite(value)) return;
                            invalidateSolved();
                            setAxes(prev => ({ ...prev, [axis]: { ...prev[axis], [term]: value } }));
                          }}
                        />
                      )))}
                    </div>
                    <svg viewBox="-128 -128 256 256" width={192} height={192} fill="none" aria-hidden>
                      <rect x={-100} y={-100} width={200} height={200} stroke="currentColor" strokeDasharray="5 5"/>
                      <g stroke={manual ? '#0d9488' : '#e05238'} strokeWidth={1.5}>
                        {gridLines(axes.X, axes.Y).map((points, i) => <polyline key={i} points={points}/>)}
                      </g>
                    </svg>
                  </div>}
                  <p className="text-label" role={manual ? undefined : 'alert'}>{t('dialog.galvo_field_cal.manual_limits')}</p>
                  <DialogButton tone={DIALOG_TONE.primary} disabled={manualBlocked}
                    onClick={handleManual} data-testid="galvo-field-cal-solve-manual">
                    {t('dialog.galvo_field_cal.step_export')}
                  </DialogButton>
                </div>
              ) : measureMode === MODE_PHOTO ? (
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center gap-4">
                    <Toggle
                      label={t('dialog.galvo_field_cal.scan_mode')}
                      checked={scanMode}
                      onChange={handleScanModeChange}
                      testId="galvo-field-cal-scan-mode"
                    />
                    {scanMode && (
                      <NumberInput
                        label={t('dialog.galvo_field_cal.scan_dpi')}
                        value={scanDpi}
                        min={50}
                        max={4800}
                        step={50}
                        onChange={handleScanDpiChange}
                        testId="galvo-field-cal-scan-dpi"
                      />
                    )}
                  </div>

                  <div>
                    <DialogButton
                      disabled={busy}
                      onClick={() => void handleChoosePhoto()}
                      data-testid="galvo-field-cal-choose-photo"
                    >
                      {busy
                        ? t('dialog.galvo_field_cal.analyzing')
                        : t('dialog.galvo_field_cal.choose_photo')}
                    </DialogButton>
                  </div>

                  {photoAnalysis && (
                    <div className="space-y-2" data-testid="galvo-field-cal-photo-result">
                      <p className="text-hint text-bb-text-muted">
                        {photoAnalysis.read.scan
                          ? t('dialog.galvo_field_cal.scan_summary', {
                              found: photoAnalysis.read.dots.length,
                              total: totalDots,
                            })
                          : t('dialog.galvo_field_cal.photo_summary', {
                              found: photoAnalysis.read.dots.length,
                              total: totalDots,
                              rms: photoAnalysis.read.cameraRmsMm.toFixed(2),
                            })}
                      </p>
                      {photoAnalysis.previewJpegBase64 && (
                        <img
                          src={`data:image/jpeg;base64,${photoAnalysis.previewJpegBase64}`}
                          alt={t('dialog.galvo_field_cal.preview_alt')}
                          className="max-h-48 rounded-bb-control border border-bb-border object-contain"
                        />
                      )}
                      {!photoAnalysis.read.scan && (
                        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                          <NumberInput
                            label={t('dialog.galvo_field_cal.top_mm')}
                            value={topMm}
                            min={1}
                            max={600}
                            step={0.1}
                            onChange={handleTopMmChange}
                            testId="galvo-field-cal-photo-top"
                          />
                          {!photoAnalysis.read.sheet && (
                            <NumberInput
                              label={t('dialog.galvo_field_cal.left_mm')}
                              value={leftMm}
                              min={1}
                              max={600}
                              step={0.1}
                              onChange={handleLeftMmChange}
                              testId="galvo-field-cal-photo-left"
                            />
                          )}
                        </div>
                      )}
                      <div>
                        <DialogButton
                          tone={DIALOG_TONE.primary}
                          disabled={busy || !plan}
                          onClick={() => void handleSolvePhoto()}
                          data-testid="galvo-field-cal-solve-photo"
                        >
                          {t('dialog.galvo_field_cal.solve')}
                        </DialogButton>
                      </div>
                    </div>
                  )}
                </div>
              ) : (
                <div className="space-y-3" data-testid="galvo-field-cal-ruler-form">
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <NumberInput
                      label={t('dialog.galvo_field_cal.top_mm')}
                      value={ruler.top}
                      min={1}
                      max={600}
                      step={0.1}
                      onChange={(v) => updateRuler({ top: v })}
                      testId="galvo-field-cal-ruler-top"
                    />
                    <NumberInput
                      label={t('dialog.galvo_field_cal.right_mm')}
                      value={ruler.right}
                      min={1}
                      max={600}
                      step={0.1}
                      onChange={(v) => updateRuler({ right: v })}
                      testId="galvo-field-cal-ruler-right"
                    />
                    <NumberInput
                      label={t('dialog.galvo_field_cal.bottom_mm')}
                      value={ruler.bottom}
                      min={1}
                      max={600}
                      step={0.1}
                      onChange={(v) => updateRuler({ bottom: v })}
                      testId="galvo-field-cal-ruler-bottom"
                    />
                    <NumberInput
                      label={t('dialog.galvo_field_cal.left_mm')}
                      value={ruler.left}
                      min={1}
                      max={600}
                      step={0.1}
                      onChange={(v) => updateRuler({ left: v })}
                      testId="galvo-field-cal-ruler-left"
                    />
                    <NumberInput
                      label={t('dialog.galvo_field_cal.diag_down_mm')}
                      value={ruler.down}
                      min={1}
                      max={900}
                      step={0.1}
                      onChange={(v) => updateRuler({ down: v })}
                      testId="galvo-field-cal-ruler-down"
                    />
                    <NumberInput
                      label={t('dialog.galvo_field_cal.diag_up_mm')}
                      value={ruler.up}
                      min={1}
                      max={900}
                      step={0.1}
                      onChange={(v) => updateRuler({ up: v })}
                      testId="galvo-field-cal-ruler-up"
                    />
                  </div>
                  <div>
                    <DialogButton
                      tone={DIALOG_TONE.primary}
                      disabled={busy || !plan}
                      onClick={() => void handleSolveRuler()}
                      data-testid="galvo-field-cal-solve-ruler"
                    >
                      {t('dialog.galvo_field_cal.solve')}
                    </DialogButton>
                  </div>
                </div>
              )}
            </div>
          </DialogSection>
        )}

        {step === STEP_EXPORT && (
          <DialogSection title={t('dialog.galvo_field_cal.step_export')}>
            <div className="space-y-3">
              {solved?.correction.basis === 'manual' ? (
                <p data-testid="galvo-field-cal-results">{t('dialog.galvo_field_cal.manual_export')}</p>
              ) : solved ? (
                <div className="space-y-1 text-label" data-testid="galvo-field-cal-results">
                  <p>
                    {t('dialog.galvo_field_cal.before_error', {
                      rms: solved.correction.beforeRmsMm.toFixed(3),
                      max: solved.correction.beforeMaxMm.toFixed(3),
                    })}
                  </p>
                  <p className="font-medium">
                    {t('dialog.galvo_field_cal.after_error', {
                      rms: solved.correction.afterRmsMm.toFixed(3),
                      max: solved.correction.afterMaxMm.toFixed(3),
                    })}
                  </p>
                  <p className="text-hint text-bb-text-muted">
                    {t('dialog.galvo_field_cal.scale_error', {
                      sx: solved.correction.scaleXPct.toFixed(2),
                      sy: solved.correction.scaleYPct.toFixed(2),
                    })}
                  </p>
                </div>
              ) : (
                <p
                  className="text-hint text-bb-text-muted"
                  data-testid="galvo-field-cal-solve-first"
                >
                  {t('dialog.galvo_field_cal.solve_first')}
                </p>
              )}
              <div className="flex flex-wrap gap-2">
                <DialogButton
                  tone={DIALOG_TONE.primary}
                  disabled={busy || !solved}
                  onClick={() => void handleExportJczCor()}
                  data-testid="galvo-field-cal-export-jcz"
                >
                  {t('dialog.galvo_field_cal.export_jcz')}
                </DialogButton>
                <DialogButton
                  disabled={busy || !solved}
                  onClick={() => void handleExportBslLensMap()}
                  data-testid="galvo-field-cal-export-bsl"
                >
                  {t('dialog.galvo_field_cal.export_bsl')}
                </DialogButton>
              </div>
            </div>
          </DialogSection>
        )}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
