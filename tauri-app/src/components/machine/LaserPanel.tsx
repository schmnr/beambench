import { FramePlacement, OriginGuide } from './FramePlacement';
import { hasUvSource } from '../../utils/galvoSource';
import { draftControls, optionsControls } from '../../commands/dialogControl';
import { laserDialogs, productionPanel } from '../../commands/workspaceControls';
import { BslSourcePass } from './BslSourcePass';
import { GcodeSourceSummary, GcodeVisibleFrameNotice } from './GcodeSourceSummary';
import { isMultiSourceGcodeProfile, visibleFramingGcodeSource } from '../../utils/gcodeSource';
import { ControllerInputs, GrblPauseNotice } from './ControllerStatus';
import { MarkingSummary } from './MarkingSummary';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import {
  ArrowUpRight,
  Crosshair,
  FileCode,
  FrameTrace,
  Pause,
  Play,
  RotateCcw,
  Send,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
  Square,
  TriangleAlert,
} from '../../icons';
import { machineService } from '../../services/machineService';
import { Button, type ButtonTone } from '../shared/Button';
import { Section } from '../shared/Panel';
import { SegmentedControl } from '../shared/SegmentedControl';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { ToolButton } from '../shared/ToolButton';
import { Tooltip } from '../shared/Tooltip';
import { JobOriginPicker } from './JobOriginPicker';
import { MachineStateBanner, MACHINE_STATE_BANNER_TONE_CLASS } from './MachineStateBanner';
import { STATE_TONE_DOT_CLASS, STATE_TONE_TEXT_CLASS, movingRunState, useMachineTone } from './stateColors';
import { CONNECTION_LABEL_KEYS } from './connectionLabels';
import { BslInputCheck } from './BslInputCheck';
import { BslDoorCheck } from './BslDoorCheck';
import { jobCanResume, machineCapabilities, supportsPause } from '../../utils/machineCapabilities';
import { machineFileExportTarget } from '../../utils/machineFileExport';
import { useActiveMachineIsGalvo } from '../../utils/galvoUi';
import { focusCapabilities } from './focusCapabilities';
import { BslFocusCard } from './BslFocusCard';
import { BslLensField } from './BslLensField';
import { CylinderCorrectionCard } from './CylinderCorrectionCard';
import { PrintAndCutBanner } from './PrintAndCutBanner';
import { GalvoRotaryQuickControl } from './GalvoRotaryQuickControl';
import { GalvoZAxisCard } from './GalvoZAxisCard';
import { RotaryQuickControl } from './RotaryQuickControl';
import { RuidaControllerFilesPanel } from './RuidaControllerFilesPanel';
import { RuidaSendJobDialog } from './RuidaSendJobDialog';
import { BslWorkLight } from './BslWorkLight';
import { BSL_CARD, BSL_CARD_TITLE } from './bslUi';
import { BslFramePreview } from './BslFramePreview';
import { LumosMonitor } from './LumosMonitor';
import { DeviceFileTransfer } from './DeviceFileTransfer';
import { RemoteHostPanel } from './RemoteHostPanel';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { LaserConnectionMode } from './LaserConnectionMode';
import { useState, useEffect, useId, useRef, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import { startPartText } from '../../utils/partText';
import { ProductionRunBox } from './ProductionRunBox';
import { useAutoStart } from './useAutoStart';
import { useFootPedalStore } from '../../stores/footPedalStore';
import { useFootPedal } from './useFootPedal';
import { useAutoStartStore } from '../../stores/autoStartStore';
import { frameSelection, isJczSession, startPointerFrame, useMachineStore } from '../../stores/machineStore';
import { useJobRecoveryStore } from '../../stores/jobRecoveryStore';
import { useUiStore } from '../../stores/uiStore';
import { usePreviewStore } from '../../stores/previewStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { effectiveStartFrom, rotaryUsesCurrentPosition } from '../../utils/startFrom';
import { useAppStore } from '../../stores/appStore';
import {
  mmToDisplay,
  displayToMm,
  roundDisplayLength,
  lengthStep,
  lengthUnitLabel,
  labelWithUnit,
} from '../../utils/lengthUnits';
import { NumberStepper } from '../shared/NumberStepper';
import { NumberInput } from '../shared/NumberInput';
import { speedInputValue, displaySpeedToMmMin, speedStepForUnit, speedUnitLabel } from '../../utils/speedUnits';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter, dialogControlClassName } from '../shared/DialogPrimitives';
import { FirstUsePanel } from './FirstUsePanel';
import { FrameShapeRow } from './FrameShapeRow';
import { JobProgressBar } from './JobProgressBar';
import { OverrideControls } from './OverrideControls';
import { PreflightDialog } from './PreflightDialog';
import { DeviceSettingsDialog } from '../dialogs/DeviceSettingsDialog';
import type { ControllerModel } from '../../types/machine';
import { sessionJobOptions } from '../../types/jobOptions';
import type {
  StartFromMode,
  AnchorPoint,
  FinishPosition,
  DirectionOrder,
  OptimizationOrderKey,
  ProjectOptimization,
} from '../../types/project';
import { DEFAULT_PROJECT_OPTIMIZATION } from '../../types/project';
import { usePanelHost } from '../../panels';
import { appService } from '../../services/appService';

/** Layout of the continue-job and last-failure blocks; colours come from the banner tones. */
const NOTICE_BLOCK = 'flex items-start gap-2 rounded-[8px] px-2.5 py-2 text-label';

const START_FROM_OPTIONS: { value: StartFromMode; labelKey: string }[] = [
  { value: 'absolute_coords', labelKey: 'panels.machine.laser.start_from.absolute_coords' },
  { value: 'current_position', labelKey: 'panels.machine.laser.start_from.current_position' },
  { value: 'user_origin', labelKey: 'panels.machine.laser.start_from.user_origin' },
];

type FrameMode = 'rectangular' | 'rubber_band' | 'contour';
const FRAME_MODE_RECTANGULAR: FrameMode = 'rectangular';
const FRAME_MODE_RUBBER_BAND: FrameMode = 'rubber_band';
const FRAME_MODE_CONTOUR: FrameMode = 'contour';
const XTOOL_V2_CAMERA_X1_LID = 'x1_lid';
const XTOOL_V2_CAMERA_X1_HEAD = 'x1_head';
const SESSION_RUNNING = 'running' as const;
const XTOOL_V2_MODEL: ControllerModel = 'xtool_v2';

/** Align both placement selects, allowing room for the profile settings button. */
const PLACEMENT_SELECT_CLASS = 'min-w-0 max-w-[180px] flex-1 overflow-hidden';

const START_FROM_STATUS_KEYS: Record<StartFromMode, string> = {
  absolute_coords: 'panels.machine.laser.start_from_status.absolute_coords',
  current_position: 'panels.machine.laser.start_from_status.current_position',
  user_origin: 'panels.machine.laser.start_from_status.user_origin',
};

const ANCHOR_TITLE_KEYS: Record<AnchorPoint, string> = {
  top_left: 'panels.machine.laser.anchor.top_left',
  top_center: 'panels.machine.laser.anchor.top_center',
  top_right: 'panels.machine.laser.anchor.top_right',
  center_left: 'panels.machine.laser.anchor.center_left',
  center: 'panels.machine.laser.anchor.center',
  center_right: 'panels.machine.laser.anchor.center_right',
  bottom_left: 'panels.machine.laser.anchor.bottom_left',
  bottom_center: 'panels.machine.laser.anchor.bottom_center',
  bottom_right: 'panels.machine.laser.anchor.bottom_right',
};

const ORDER_KEY_LAYER: OptimizationOrderKey = 'layer';
const ORDER_KEY_GROUP: OptimizationOrderKey = 'group';
const ORDER_KEY_PRIORITY: OptimizationOrderKey = 'priority';
const ORDER_KEYS: OptimizationOrderKey[] = [ORDER_KEY_LAYER, ORDER_KEY_GROUP, ORDER_KEY_PRIORITY];

function cloneOptimization(optimization: ProjectOptimization): ProjectOptimization {
  return JSON.parse(JSON.stringify(optimization)) as ProjectOptimization;
}

function isExportCancelledError(error: unknown): boolean {
  return error instanceof Error && error.message === 'Export cancelled';
}

function positioningHelpUrl(language?: string): string {
  const locale = language?.startsWith('fr') ? 'fr' : 'en';
  return `https://beambench.com/${locale}/docs/explainers/job-origin-vs-workspace-origin`;
}

/** Label + checkbox row used throughout the optimization dialog. */
function CheckboxRow(props: {
  testId: string;
  label: string;
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <Toggle
      testId={props.testId}
      label={props.label}
      checked={props.checked}
      onChange={props.onChange}
      disabled={props.disabled}
    />
  );
}

const DIRECTION_ORDER_OPTIONS: { value: DirectionOrder; key: string }[] = [
  { value: 'none', key: 'panels.machine.laser.direction_none' },
  { value: 'top_down', key: 'panels.machine.laser.direction_top_down' },
  { value: 'bottom_up', key: 'panels.machine.laser.direction_bottom_up' },
  { value: 'left_right', key: 'panels.machine.laser.direction_left_right' },
  { value: 'right_left', key: 'panels.machine.laser.direction_right_left' },
];
const FINISH_POSITION_OPTIONS: { value: FinishPosition; key: string }[] = [
  { value: 'origin', key: 'panels.machine.laser.finish_return_to_origin' },
  { value: 'dont_move', key: 'panels.machine.laser.finish_dont_move' },
  { value: 'custom_xy', key: 'panels.machine.laser.finish_custom_xy' },
];

/** Group heading inside the optimization dialog. */
const OPTIMIZATION_LEGEND = 'mb-1 text-label font-medium text-bb-text-muted';
/** A number field inside the optimization dialog. */
const OPTIMIZATION_NUMBER = `${dialogControlClassName} w-24`;

/** A galvo card with a heading, or nothing around the children when off. */
function GalvoCard({ on, title, actions, children }: { on: boolean; title: string; actions?: ReactNode; children: ReactNode }) {
  if (!on) return <>{children}</>;
  return (
    <section className={BSL_CARD} aria-label={title}>
      {actions ? (
        <div className="flex flex-wrap items-center justify-between gap-1.5">
          <h3 className={BSL_CARD_TITLE}>{title}</h3>
          {actions}
        </div>
      ) : <h3 className={BSL_CARD_TITLE}>{title}</h3>}
      {children}
    </section>
  );
}

/**
 * A headed section of the panel: a card on a galvo, so each section can be
 * told apart among the galvo cards, and a hairline-separated section otherwise.
 */
function SectionCard({ galvo, title, actions, children }: { galvo: boolean; title: string; actions?: ReactNode; children: ReactNode }) {
  if (galvo) return <GalvoCard on title={title} actions={actions}>{children}</GalvoCard>;
  return <Section title={title} actions={actions}>{children}</Section>;
}

/**
 * A section of the panel without a card or heading: on a galvo the children
 * sit in the panel's padded column.
 */
function PlainSection({ galvo, children }: { galvo: boolean; children: ReactNode }) {
  if (galvo) return <>{children}</>;
  return <Section>{children}</Section>;
}

function LocalLaserPanel() {
  const { t, i18n } = useTranslation();
  const { orientation } = usePanelHost();
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const frameSpeed = useUiStore((s) => s.moveWindowJogFeedRateMmMin);
  const setFrameSpeed = useUiStore((s) => s.setMoveWindowJogFeedRateMmMin);
  const startInFlightRef = useRef(false);
  const laserFrameWarningId = useId();
  const project = useProjectStore((s) => s.project);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const setStartFrom = useProjectStore((s) => s.setStartFrom);
  const setOriginGuide = useProjectStore((s) => s.setOriginGuide);
  const remotePlacement = useRemoteHostStore((s) => s.enabled);
  const setJobOrigin = useProjectStore((s) => s.setJobOrigin);
  const updateCutEntry = useProjectStore((s) => s.updateCutEntry);
  const sessionState = useMachineStore((s) => s.sessionState);
  const capabilities = useMachineStore((s) => s.capabilities);
  const runtimeControllerModel = useMachineStore((s) => (s.connectionPreview ? null : s.runtimeControllerModel));
  const bslSession = useMachineStore((s) => s.runtimeControllerModel === 'bsl');
  const jczSession = useMachineStore(isJczSession);
  const xtoolV2Session = useMachineStore((s) => s.runtimeControllerModel === 'xtool_v2');
  const aliencellWifiSession = useMachineStore((s) => s.runtimeControllerModel === 'aliencell_wifi');
  const xtoolV2Measure = useMachineStore((s) => s.xtoolV2Measure);
  const captureXToolV2Camera = useMachineStore((s) => s.captureXToolV2Camera);
  const captureAliencellCamera = useMachineStore((s) => s.captureAliencellCamera);
  // Galvo and Ruida framing runs with the laser off (pointer / zero-power frame).
  const driverLaserOffFrameOnly = useMachineStore((s) =>
    s.runtimeControllerModel === 'ruida' ||
    (s.controllerSelection.mode === 'known_driver' &&
      (s.controllerSelection.driver === 'ruida' ||
        s.controllerSelection.driver === 'xtool_d1' ||
        s.controllerSelection.driver === 'xtool_v2' ||
        s.controllerSelection.driver === 'aliencell_wifi' ||
        s.controllerSelection.driver === 'jcz_galvo')),
  );
  const profiles = useMachineStore((s) => s.profiles) ?? [];
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const jobProgress = useMachineStore((s) => s.jobProgress);
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const preflightReport = useMachineStore((s) => s.preflightReport);
  const emergencyStop = useMachineStore((s) => s.emergencyStop);
  const heightRevision = useMachineStore(s => s.bslHeightRevision);
  const stopCount = useMachineStore((s) => s.emergencyStopGeneration);
  const lastJobFailure = useMachineStore((s) => s.lastJobFailure);
  const dismissJobFailure = useMachineStore((s) => s.dismissJobFailure);
  const recoverySummary = useJobRecoveryStore((s) => s.summary);
  const recoveryPhase = useJobRecoveryStore((s) => s.phase);
  const recoveryError = useJobRecoveryStore((s) => s.error);
  const beginContinue = useJobRecoveryStore((s) => s.beginContinue);
  const startHere = useJobRecoveryStore((s) => s.startHere);
  const discardRecovery = useJobRecoveryStore((s) => s.discard);
  const setActiveProfile = useMachineStore((s) => s.setActiveProfile);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  const loadProfiles = useMachineStore((s) => s.loadProfiles);
  const bslFrame = useMachineStore((s) => s.bslFrame);
  const frameJob = useMachineStore((s) => s.frameJob);
  const finishFraming = useMachineStore((s) => s.finishFraming);
  const loading = useMachineStore((s) => s.loading);
  const runPreflight = useMachineStore((s) => s.runPreflight);
  const startJob = useMachineStore((s) => s.startJob);
  const pauseJob = useMachineStore((s) => s.pauseJob);
  const resumeJob = useMachineStore((s) => s.resumeJob);
  const setWorkOrigin = useMachineStore((s) => s.setWorkOrigin);

  const jobOptions = useUiStore((s) => s.jobOptions);
  const updateJobOptions = useUiStore((s) => s.updateJobOptions);

  // Post-M1 optimization lives on the project, not the machine store.
  // `DEFAULT_PROJECT_OPTIMIZATION` covers pre-Phase-1 project fixtures
  // that may not have an `optimization` block populated yet.
  const projectOptimization: ProjectOptimization = useProjectStore(
    (s) => s.project?.optimization ?? DEFAULT_PROJECT_OPTIMIZATION,
  );
  const setOptimization = useProjectStore((s) => s.setOptimization);
  const exportGcode = useProjectStore((s) => s.exportGcode);
  const exportRuidaRd = useProjectStore((s) => s.exportRuidaRd);
  const exportOfflineMachineFile = useProjectStore((s) => s.exportOfflineMachineFile);

  const showLastPosition = useUiStore((s) => s.showLastPosition);
  const toggleShowLastPosition = useUiStore((s) => s.toggleShowLastPosition);

  const previewState = usePreviewStore((s) => s.state);
  const generatePreview = usePreviewStore((s) => s.generatePreview);

  const showPreflightDialog = useMachineStore((s) => s.showPreflightDialog);
  const openPreflightDialog = useMachineStore((s) => s.openPreflightDialog);
  const closePreflightDialog = useMachineStore((s) => s.closePreflightDialog);

  const [showDevicesDialog, setShowDevicesDialog] = useState<boolean | 'focus'>(false);
  const openFocusSetup = () => setShowDevicesDialog('focus');
  const deviceSetup = showDevicesDialog === 'focus' ? { kind: 'bsl_setup' as const } : undefined;
  const [frameConfirm, setFrameConfirm] = useState(false);
  const [frameLaserOnConfirm, setFrameLaserOnConfirm] = useState(false);
  const [frameShiftArmed, setFrameShiftArmed] = useState(false);
  const [laserFrameRequested, setLaserFrameRequested] = useState(false);
  const [useVisibleFramingSource, setUseVisibleFramingSource] = useState(true);
  const [showOptDialog, setShowOptDialog] = useState(false);
  const [optimizationDraft, setOptimizationDraft] =
    useState<ProjectOptimization>(projectOptimization);
  const optimizationSnapshotRef = useRef<ProjectOptimization>(
    cloneOptimization(projectOptimization),
  );
  // The shape lives in the store: a running galvo frame follows a change to
  // it, whichever panels are open.
  const chosenFrameMode = useMachineStore((s) => s.frameMode);
  const setFrameMode = useMachineStore((s) => s.setFrameMode);
  const frameNotice = useMachineStore((s) => s.frameNotice);
  const inchReports = useMachineStore(s => Number(s.controllerSettings?.['$13']) === 1);
  const machineCoordinatesValid = useMachineStore(s => s.machineCoordinatesValid);
  const frameSelectedOnly = useMachineStore((s) => s.frameSelectedOnly);
  const setFrameSelectedOnly = useMachineStore((s) => s.setFrameSelectedOnly);
  const [startInFlight, setStartInFlight] = useState(false);
  const [preflightActionBusy, setPreflightActionBusy] = useState(false);
  const [preflightOnly, setPreflightOnly] = useState(false);
  const [showSendDialog, setShowSendDialog] = useState(false);
  const [ruidaFilesRefreshKey, setRuidaFilesRefreshKey] = useState(0);
  const [lensSwitchBusy, setLensSwitchBusy] = useState(false);
  const [crosshairFraming, setCrosshairFraming] = useState(false);
  const [crosshairBusy, setCrosshairBusy] = useState(false);

  // Reset frameConfirm after 3 seconds
  useEffect(() => {
    if (frameConfirm) {
      const timeout = setTimeout(() => {
        setFrameConfirm(false);
        setFrameLaserOnConfirm(false);
      }, 3000);
      return () => clearTimeout(timeout);
    }
  }, [frameConfirm]);

  useEffect(() => {
    const isEditableTarget = (target: EventTarget | null) => {
      return (
        target instanceof HTMLElement &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
      );
    };
    const handleKey = (event: KeyboardEvent) => {
      if (!isEditableTarget(event.target)) {
        setFrameShiftArmed(event.shiftKey);
      }
    };
    const clear = () => setFrameShiftArmed(false);
    window.addEventListener('keydown', handleKey);
    window.addEventListener('keyup', handleKey);
    window.addEventListener('blur', clear);
    return () => {
      window.removeEventListener('keydown', handleKey);
      window.removeEventListener('keyup', handleKey);
      window.removeEventListener('blur', clear);
    };
  }, []);

  const activeProfile = activeProfileId ? profiles.find((p) => p.id === activeProfileId) : null;
  const activeFeatures = machineCapabilities(activeProfile, runtimeControllerModel, capabilities);
  const activeDriver = activeFeatures.driver;
  const hasVisibleFramingSource =
    isMultiSourceGcodeProfile(activeProfile) && Boolean(visibleFramingGcodeSource(activeProfile));
  const isRuida = activeDriver === 'ruida';
  const isLihuiyu = activeFeatures.lihuiyu;
  const laserOffFrameOnly = driverLaserOffFrameOnly || isRuida;
  const machineFileExport = machineFileExportTarget(activeProfile, runtimeControllerModel);
  const xtoolV2Model = (activeProfile?.xtool_v2_model ?? '').toLowerCase();
  const xtoolV2IsX1 = xtoolV2Model === 'x1';
  const xtoolV2NeedsThicknessPrompt =
    (xtoolV2Model === 'p3' || xtoolV2IsX1) &&
    project != null &&
    project.material_height_mm == null;
  const showCylinderCorrection =
    machineCapabilities(activeProfile, xtoolV2Session ? XTOOL_V2_MODEL : undefined).cylinderCorrection &&
    project != null &&
    !activeProfile?.rotary_enabled;
  // Rotary jobs always start where the head is. The project keeps its own
  // choice for when rotary is switched off.
  const rotaryLocksStartFrom = rotaryUsesCurrentPosition(activeProfile);
  const startFrom = effectiveStartFrom(project, activeProfile);
  const jobOrigin = project?.job_origin ?? 'top_left';
  const isAbsoluteStart = startFrom === 'absolute_coords';
  const isAlarmState = sessionState === 'alarm' || machineStatus?.run_state === 'alarm';
  const effectiveSessionState = isAlarmState ? 'alarm' : sessionState;
  const repeatOptions = useAutoStartStore((s) => s.repeatOptions);
  const requestedSelectionOptions = useUiStore((s) => s.showSelectionJobOptions);
  const showSelectionOptions = requestedSelectionOptions || !!repeatOptions?.cut_selected_graphics || !!repeatOptions?.use_selection_origin;
  const hiddenSelectionJobOptionsActive = !showSelectionOptions &&
    (jobOptions.cut_selected_graphics || jobOptions.use_selection_origin);

  const machineTone = useMachineTone();

  const focus = focusCapabilities(activeProfile);
  const bslProfile = activeProfile?.firmware_type.toLowerCase() === 'bsl' ? activeProfile : null;
  // A galvo has no head to move or home: its panel leaves out the controls
  // for that and shows each section as a headed card.
  const isGalvo = useActiveMachineIsGalvo();
  const galvoLensSlots =
    activeProfile?.galvo && (activeFeatures.bsl || activeFeatures.jcz)
      ? (activeProfile.galvo.lens_slots ?? [])
      : [];
  const activeLensSlotId = activeProfile?.galvo?.active_lens_slot_id ?? '';
  const pauseAvailable = useMachineStore(supportsPause);
  // Only a galvo's positioning light can trace artwork edges: a choice made
  // on one falls back to the box on a moving-head laser.
  const frameMode =
    chosenFrameMode === FRAME_MODE_CONTOUR && !isGalvo ? FRAME_MODE_RECTANGULAR : chosenFrameMode;
  const galvoTall = isGalvo && orientation !== 'wide';
  const profileLaserOnFraming = !laserOffFrameOnly && (activeProfile?.laser_on_when_framing ?? false);
  const laserOnFramingArmed = !laserOffFrameOnly && (frameConfirm
    ? frameLaserOnConfirm
    : profileLaserOnFraming || laserFrameRequested || frameShiftArmed);

  const isConnected =
    sessionState === 'ready' ||
    sessionState === 'running' ||
    sessionState === 'paused' ||
    sessionState === 'alarm';
  const isIdleState =
    machineStatus?.run_state === 'idle' ||
    (sessionState === 'ready' && (!machineStatus || machineStatus.run_state === 'unknown'));
  const canUseMotionControls = isIdleState && !isAlarmState;
  const hasJob = jobProgress !== null;
  // Ruida User Origin (0xD8 0x11) uses the Origin stored on the controller keypad,
  // not a host-captured coordinate on project.user_origin.
  const positioningReady = startFrom !== 'user_origin' || isRuida || project?.user_origin != null;
  const isJobActive =
    jobProgress?.state === 'preparing' ||
    jobProgress?.state === 'ready_to_run' ||
    jobProgress?.state === 'running' ||
    jobProgress?.state === 'paused';
  const placementLocked = isJobActive || startInFlight || sessionState === 'running' || sessionState === 'paused';
  const continuousFrame = isJobActive ? jobProgress?.continuous_frame : undefined;
  // A frame the JCZ driver repeats follows the artwork while it runs.
  const liveFrame = jczSession && isGalvo && continuousFrame !== undefined;
  const canStart =
    capabilities?.can_run_job === true &&
    sessionState === 'ready' &&
    machineStatus?.run_state === 'idle' &&
    !loading &&
    previewState !== 'generating' &&
    !startInFlight &&
    !bslFrame?.pointer && !crosshairBusy &&
    !isJobActive &&
    positioningReady;
  const canSendToController = isConnected && capabilities?.can_send_to_controller === true;
  const hasControllerStorage = isConnected && capabilities?.has_controller_storage === true;
  // Older setups can label a UV source as fiber. Check its preset too.
  // The service checks both again before any physical frame.
  const uvSource = isGalvo && hasUvSource(activeProfile?.galvo);
  const checkPresetId = isConnected && (bslSession || jczSession) && !uvSource
    ? activeProfile?.preset_id : null;
  const [uvPresetId, setUvPresetId] = useState<string | null>(null);
  useEffect(() => {
    if (!checkPresetId) return;
    let current = true;
    void machineService.getMachineProfilePresets().then(presets => {
      const preset = presets.find(item => item.id === checkPresetId);
      if (current) setUvPresetId(preset?.source_capabilities?.source_kind === 'uv' ? checkPresetId : null);
    }).catch(() => { /* A failed lookup leaves the controller guard in effect. */ });
    return () => { current = false; };
  }, [checkPresetId]);
  const uvFrameBlocked = uvSource || (!!checkPresetId && uvPresetId === checkPresetId) ||
    (xtoolV2Session && xtoolV2Model === 'f2_ultra_uv');
  const canConfigureFrame = !uvFrameBlocked && capabilities?.can_frame === true && canUseMotionControls;
  const showFrameControls =
    !uvFrameBlocked && isConnected && !isJobActive && !(isGalvo && activeProfile?.rotary_enabled) && ((!bslSession && !xtoolV2Session) || capabilities?.can_frame === true);
  const outputLayers = new Set(project?.layers.filter(layer =>
    layer.enabled && !layer.is_tool_layer && layer.entries[0]?.operation !== 'tool' &&
    layer.entries.some(entry => entry.output_enabled)).map(layer => layer.id));
  // An explicit selection may include tool geometry. The planner expands groups.
  const frameTarget = project?.objects.some(object => frameSelectedOnly
    ? selectedObjectIds.includes(object.id)
    : object.visible && object.data.type !== 'group' && outputLayers.has(object.layer_id));
  const canFrame = canConfigureFrame && positioningReady && frameTarget && !loading;
  const canPause = jobProgress?.state === 'running';
  const showResume = pauseAvailable && jobProgress?.state === 'paused';
  // A galvo laser can still report idle while the desktop writes a list.
  const bslControls = bslSession && capabilities?.can_run_job === true;
  const bslStatusOnly = bslSession && !bslControls;
  const bslCanStop = bslSession && (isConnected || sessionState === 'validating');
  const autoStartPart = useAutoStartStore((s) => s.countdown);
  const canStop = isJobActive || bslCanStop || !!autoStartPart;
  // Red text and edge, not a solid fill: the top bar's emergency Stop is the one solid red control.
  const stopButton = (
    <Button
      data-testid="stop-button"
      tone="danger"
      fill
      icon={<Square size={16} weight="fill" aria-hidden />}
      disabled={!canStop}
      onClick={() => { useAutoStartStore.getState().stop(); void emergencyStop(); }}
    >
      {t('panels.machine.laser.stop')}
    </Button>
  );

  useEffect(() => {
    if (hiddenSelectionJobOptionsActive) {
      updateJobOptions({ cut_selected_graphics: false, use_selection_origin: false });
    }
  }, [hiddenSelectionJobOptionsActive, updateJobOptions]);

  const handleSelectLensSlot = (slotId: string) => {
    if (!activeProfile || !slotId || slotId === activeLensSlotId) return;
    setLensSwitchBusy(true);
    void machineService
      .selectGalvoLensSlot(activeProfile.id, slotId)
      .then(() => loadProfiles())
      .then(() => {
        usePreviewStore.getState().invalidate();
      })
      .catch((err) => {
        useNotificationStore.getState().push(wrapBackendError(String(err)), 'error');
      })
      .finally(() => {
        setLensSwitchBusy(false);
      });
  };

  const hasArtwork = (() => {
    if (!project || project.objects.length === 0) return false;
    const activeLayerIds = new Set(
      project.layers
        .filter((layer) => layer.enabled && !layer.is_tool_layer)
        .map((layer) => layer.id),
    );
    if (activeLayerIds.size === 0) {
      return project.layers.length === 0 && project.objects.some((obj) => obj.visible !== false);
    }
    return project.objects.some((obj) => obj.visible !== false && activeLayerIds.has(obj.layer_id));
  })();

  useEffect(() => {
    if (!isConnected || (!continuousFrame && !bslSession)) {
      setCrosshairFraming(false);
    }
  }, [isConnected, continuousFrame, bslSession, stopCount]);

  const handleToggleCrosshairFrame = async () => {
    if (crosshairBusy) return;
    useAutoStartStore.getState().stop(true);
    if (crosshairFraming) {
      setCrosshairBusy(true);
      try {
        if (continuousFrame) {
          await finishFraming(continuousFrame.id);
        } else {
          await emergencyStop(t('panels.machine.laser.framing_stopped'));
        }
        setCrosshairFraming(false);
      } catch (e) {
        useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
      } finally {
        setCrosshairBusy(false);
      }
      return;
    }
    setCrosshairBusy(true);
    try {
      const target = hasArtwork ? 'job_center' : 'field_center';
      const progress = await startPointerFrame('crosshair', () => machineService.galvoFrameCenterCrosshair(target));
      if (progress) setCrosshairFraming(true);
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    } finally {
      setCrosshairBusy(false);
    }
  };

  const handleFrame = async (laserOnOverride: boolean) => {
    try {
      await frameJob(
        frameMode,
        frameSelection() ?? undefined,
        !laserOffFrameOnly && laserOnOverride,
        hasVisibleFramingSource ? useVisibleFramingSource : undefined,
      );
      setFrameConfirm(false);
      setFrameLaserOnConfirm(false);
      setLaserFrameRequested(false);
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
      setFrameConfirm(false);
      setFrameLaserOnConfirm(false);
    }
  };

  const handleFrameClick = (shiftKey: boolean) => {
    useAutoStartStore.getState().stop(true);
    // Check the modifier on the click itself. Hover state can outlive Shift.
    const armed = !laserOffFrameOnly && (profileLaserOnFraming || laserFrameRequested || shiftKey);
    if (frameConfirm) {
      if (armed !== frameLaserOnConfirm) {
        setFrameLaserOnConfirm(armed);
        return;
      }
      void handleFrame(armed);
    } else {
      setFrameLaserOnConfirm(armed);
      setFrameConfirm(true);
    }
  };

  const handleSaveMachineFile = async () => {
    if (!machineFileExport) return;
    try {
      if (machineFileExport.kind === 'gcode') {
        const exported = await exportGcode();
        if (exported) {
          useNotificationStore
            .getState()
            .push(t('panels.machine.laser.notifications.gcode_exported'), 'info');
        }
      } else if (machineFileExport.kind === 'ruida_rd') {
        const exported = await exportRuidaRd();
        if (exported) {
          useNotificationStore
            .getState()
            .push(t('panels.machine.laser.notifications.rd_exported'), 'info');
        }
      } else if (machineFileExport.offlineFormat) {
        const exported = await exportOfflineMachineFile(machineFileExport.offlineFormat);
        if (exported) {
          useNotificationStore
            .getState()
            .push(t('panels.machine.laser.notifications.offline_exported'), 'info');
        }
      }
    } catch (e) {
      if (isExportCancelledError(e)) return;
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  };

  /** Resolves true when the job was started. */
  const handleStart = async (automatic?: () => boolean, pedal = false): Promise<boolean> => {
    if (startInFlightRef.current) return false;

    setPreflightOnly(false);
    startInFlightRef.current = true;
    setStartInFlight(true);
    const stopGeneration = useMachineStore.getState().emergencyStopGeneration;

    const stillValid = () => useMachineStore.getState().emergencyStopGeneration === stopGeneration
      && useProjectStore.getState().project === project
      && useMachineStore.getState().activeProfileId === activeProfileId
      && (!automatic || automatic());

    try {
      let previewReady = previewState === 'current';
      if (!previewReady) {
        previewReady = await generatePreview();
      }
      if (!previewReady || !stillValid()) {
        return false;
      }

      const report = await runPreflight();
      if (!report || !stillValid()) return false;
      const auto = useAutoStartStore.getState();
      // Approval for one job cannot authorize unattended repeats by itself.
      const acceptWarnings = !!automatic && report.outcome === 'pass_with_warnings'
        && (pedal ? useFootPedalStore.getState().allowAdvisories :
          auto.allowAdvisories && (auto.repeatOptions?.allowAdvisories ?? true));
      if (report.outcome === 'pass' || acceptWarnings) {
        if (automatic) useAutoStartStore.getState().clearCountdown();
        if (acceptWarnings) await startJob(true);
        else await startJob();
        const started = useMachineStore.getState().error === null;
        if (!started && automatic) useAutoStartStore.getState().stop(true);
        return started;
      }
      openPreflightDialog();
      return false;
    } finally {
      startInFlightRef.current = false;
      setStartInFlight(false);
    }
  };

  // The next part of a counted run can start by itself after a countdown.
  // The hook lives here so that it goes through this same Start.
  const autoStartSeconds = useAutoStart(canStart && !frameConfirm, handleStart);
  useFootPedal(canStart && !frameConfirm, valid => handleStart(valid, true));

  const checkBslJob = async () => {
    setPreflightOnly(true);
    const generation = useMachineStore.getState().emergencyStopGeneration;
    const report = await runPreflight();
    if (report && useMachineStore.getState().emergencyStopGeneration === generation &&
        useProjectStore.getState().project === project &&
        useMachineStore.getState().activeProfileId === activeProfileId) {
      openPreflightDialog();
    }
  };

  const applyRasterRecommendation = async (kind: 'overscan' | 'speed', value: number) => {
    if (!project) return;
    setPreflightActionBusy(true);
    try {
      for (const layer of project.layers) {
        if (!layer.enabled || layer.is_tool_layer) continue;
        for (const entry of layer.entries) {
          if (!entry.output_enabled) continue;
          if (
            kind === 'overscan' &&
            entry.raster_settings &&
            entry.raster_settings.overscan_mm < value
          ) {
            await updateCutEntry(layer.id, entry.id, {
              raster_settings: { ...entry.raster_settings, overscan_mm: value },
            });
          } else if (kind === 'speed' && entry.speed_mm_min > value) {
            await updateCutEntry(layer.id, entry.id, { speed_mm_min: value });
          }
        }
      }
      await generatePreview();
      await runPreflight();
    } finally {
      setPreflightActionBusy(false);
    }
  };

  const handleContinueAfterAdvisories = async () => {
    setPreflightActionBusy(true);
    try {
      closePreflightDialog();
      await startJob(true);
    } finally {
      setPreflightActionBusy(false);
    }
  };

  const handleApplyRecommendedOverscan = (value: number) => {
    return applyRasterRecommendation('overscan', value);
  };

  const handleApplyRecommendedSpeed = (value: number) => {
    return applyRasterRecommendation('speed', value);
  };

  const updateOptimizationDraft = (patch: Partial<ProjectOptimization>) => {
    setOptimizationDraft((current) => ({ ...current, ...patch }));
  };

  const setDraftOrderKey = (key: OptimizationOrderKey, enabled: boolean) => {
    setOptimizationDraft((current) => {
      const nextKeys = enabled
        ? ORDER_KEYS.filter(
            (candidate) => candidate === key || current.ordering.includes(candidate),
          )
        : current.ordering.filter((candidate) => candidate !== key);
      return { ...current, ordering: nextKeys };
    });
  };

  const openOptimizationDialog = () => {
    const snapshot = cloneOptimization(projectOptimization);
    optimizationSnapshotRef.current = snapshot;
    setOptimizationDraft(cloneOptimization(snapshot));
    setShowOptDialog(true);
  };

  useEffect(() => laserDialogs.register(action => {
    if (action === 'laser.preflight') return checkBslJob();
    openOptimizationDialog();
  }));

  const handleOptimizationOk = async () => {
    await setOptimization(optimizationDraft);
    setShowOptDialog(false);
  };

  const orderControls = draftControls({
    orderLayer: optimizationDraft.ordering.includes(ORDER_KEY_LAYER),
    orderGroup: optimizationDraft.ordering.includes(ORDER_KEY_GROUP),
    orderPriority: optimizationDraft.ordering.includes(ORDER_KEY_PRIORITY),
    customStart: optimizationDraft.start_point_x != null && optimizationDraft.start_point_y != null,
  }, {
    orderLayer: v => setDraftOrderKey(ORDER_KEY_LAYER, v), orderGroup: v => setDraftOrderKey(ORDER_KEY_GROUP, v),
    orderPriority: v => setDraftOrderKey(ORDER_KEY_PRIORITY, v),
    customStart: v => updateOptimizationDraft({ start_point_x: v ? 0 : null, start_point_y: v ? 0 : null }),
  });
  const basicControls = optionsControls(optimizationDraft, next => {
    if (next.finish_position !== optimizationDraft.finish_position) {
      next.finish_x = next.finish_y = next.finish_position === 'custom_xy' ? 0 : null;
    }
    setOptimizationDraft(next);
  }, handleOptimizationOk, {
    direction_order: DIRECTION_ORDER_OPTIONS.map(o => o.value), finish_position: FINISH_POSITION_OPTIONS.map(o => o.value),
  });
  const optimizationControls = {
    ...basicControls, state: { ...optimizationDraft, ...Object(orderControls.state) },
    editable: [...(basicControls.editable ?? []), ...(orderControls.editable ?? [])],
    change: (key: string, value: unknown) => orderControls.editable?.includes(key)
      ? orderControls.change?.(key, value) : basicControls.change?.(key, value),
  };

  const handleOptimizationCancel = () => {
    setOptimizationDraft(cloneOptimization(optimizationSnapshotRef.current));
    setShowOptDialog(false);
  };

  // State row: a dot in the machine's colour, the detailed label, and the line count during a job.
  // A ready machine that is moving shows teal, so the label names the run state.
  const connectionRunState = movingRunState(effectiveSessionState, machineStatus?.run_state ?? null);
  const connectionStatus = (
    <div className="flex min-h-[18px] flex-wrap items-center gap-x-2 gap-y-0.5 text-label" data-testid="connection-bar">
      <span aria-hidden="true" className={`h-2 w-2 shrink-0 rounded-full ${STATE_TONE_DOT_CLASS[machineTone]}`} />
      <span
        className={`font-medium ${
          machineTone === 'alarm' || machineTone === 'paused' ? STATE_TONE_TEXT_CLASS[machineTone] : 'text-bb-text'
        }`}
      >
        {connectionRunState
          ? t(`panels.machine.status.run_state.${connectionRunState}`)
          : CONNECTION_LABEL_KEYS[effectiveSessionState]
            ? t(CONNECTION_LABEL_KEYS[effectiveSessionState])
            : effectiveSessionState}
      </span>
      {jobProgress && (
        <span className="ml-auto text-hint text-bb-text-muted tabular-nums">
          {t('panels.machine.job_progress.lines', {
            acknowledged: jobProgress.acknowledged_lines,
            total: jobProgress.total_lines,
          })}
        </span>
      )}
    </div>
  );
  // Job preflight uses the imported alarm level when present, including active-low.
  // Only older profiles with an input but no alarm level use a measured comparison.
  const door = bslProfile?.galvo;
  const comparisonBit = door && !door.cover_check_disabled && door.cover_alarm_high == null
    ? door.cover_input_bit : null;
  const wide = orientation === 'wide';
  // Gantry sections bring their own padding and hairlines; galvo cards sit in a padded column.
  const regionClass = isGalvo
    ? 'flex flex-col gap-2'
    : wide
      ? 'flex flex-col'
      : 'flex flex-col [&+&]:shadow-[inset_0_1px_0_rgb(var(--bb-border))]';
  const frameModeControl = (disabled: boolean) => (
    <FrameShapeRow testId="frame-mode-toggle">
      <SegmentedControl
        label={t('panels.machine.laser.frame_mode')}
        value={frameMode}
        onChange={setFrameMode}
        disabled={disabled}
        options={[
          {
            value: FRAME_MODE_RECTANGULAR,
            label: (
              <Tooltip label={t('panels.machine.laser.rectangular_frame')}>
                <span>{t('panels.machine.laser.frame_mode_rect')}</span>
              </Tooltip>
            ),
          },
          {
            value: FRAME_MODE_RUBBER_BAND,
            label: (
              <Tooltip label={t('panels.machine.laser.rubber_band_frame')}>
                <span>{t('panels.machine.laser.frame_mode_hull')}</span>
              </Tooltip>
            ),
          },
          ...(isGalvo
            ? [
                {
                  value: FRAME_MODE_CONTOUR,
                  label: (
                    <Tooltip label={t('panels.machine.laser.trace_frame')}>
                      <span>{t('panels.machine.laser.frame_mode_trace')}</span>
                    </Tooltip>
                  ),
                },
              ]
            : []),
        ]}
      />
    </FrameShapeRow>
  );
  const frameSelectionToggle = (disabled: boolean) => (
    <Tooltip label={t('panels.machine.laser.frame_selection_only_hint')}>
      <div>
        <Toggle
          asSwitch
          label={t('panels.machine.laser.frame_selection_only')}
          testId="frame-selection-toggle"
          checked={frameSelectedOnly}
          disabled={disabled}
          onChange={setFrameSelectedOnly}
        />
      </div>
    </Tooltip>
  );
  const frameButtonTone: ButtonTone = laserOnFramingArmed ? 'danger' : frameConfirm ? 'caution' : 'default';
  const anchorLabels = Object.fromEntries(
    Object.entries(ANCHOR_TITLE_KEYS).map(([anchor, key]) => [anchor, t(key)]),
  ) as Record<AnchorPoint, string>;

  // A profile without lens maps can still check a job, even when Start is unavailable.
  const checkJobButton = bslSession && bslProfile?.galvo && project && !bslProfile.rotary_enabled &&
    effectiveSessionState === 'ready' && (
      <Button wrap disabled={loading || !isIdleState || isJobActive || startInFlight}
        className="min-h-[38px]" icon={<ShieldCheck size={16} aria-hidden />} onClick={() => void checkBslJob()}>
        {t('dialog.device_settings.bsl_check_job')}
      </Button>
    );

  // The action of the Frame section, at the end of its heading row.
  const frameActions = isConnected && continuousFrame ? (
    <div className="ml-auto flex flex-wrap justify-end gap-1.5">
      {isGalvo && !bslSession && crosshairFraming && (
        <Button
          size="compact"
          tone="tint"
          data-testid="galvo-crosshair-frame-button"
          icon={<Square size={14} aria-hidden />}
          disabled={crosshairBusy || continuousFrame.finishing || jobProgress?.state === 'paused'}
          onClick={() => void handleToggleCrosshairFrame()}
        >
          {t('panels.machine.laser.stop_crosshair')}
        </Button>
      )}
      <Button
        data-testid="frame-button"
        disabled={continuousFrame.finishing || jobProgress?.state === 'paused'}
        onClick={() => void finishFraming(continuousFrame.id)}
      >
        {continuousFrame.finishing
          ? t('panels.machine.laser.finishing_frame')
          : t('panels.machine.laser.finish_framing')}
      </Button>
    </div>
  ) : showFrameControls ? (
    <div className="ml-auto flex flex-wrap justify-end gap-1.5">
      {isGalvo && !bslSession && !activeProfile?.rotary_enabled && (
        <Tooltip
          label={
            hasArtwork
              ? t('panels.machine.laser.frame_crosshair_job_hint')
              : t('panels.machine.laser.frame_crosshair_field_hint')
          }
        >
          <div>
            <Button
              size="compact"
              data-testid="galvo-crosshair-frame-button"
              icon={<Crosshair size={14} aria-hidden />}
              disabled={!canConfigureFrame || loading || crosshairBusy}
              onClick={() => void handleToggleCrosshairFrame()}
            >
              {t('panels.machine.laser.frame_crosshair')}
            </Button>
          </div>
        </Tooltip>
      )}
      <Button
        data-testid="frame-button"
        tone={frameButtonTone}
        wrap
        icon={<FrameTrace size={16} aria-hidden />}
        disabled={!canFrame}
        onMouseMove={(e) => setFrameShiftArmed(e.shiftKey)}
        onMouseLeave={() => setFrameShiftArmed(false)}
        onClick={(e) => handleFrameClick(e.shiftKey)}
        // Disabled until User Origin is set. Keep its native title.
        title={
          positioningReady ? undefined : t('panels.machine.laser.user_origin_required_title')
        }
      >
        {frameConfirm
          ? laserOnFramingArmed
            ? t('panels.machine.laser.confirm_laser_frame')
            : t('panels.machine.laser.confirm_frame')
          : laserOnFramingArmed
            ? t('panels.machine.laser.frame_laser_on')
            : t('panels.machine.laser.frame')}
      </Button>
    </div>
  ) : null;

  const jobRegion = (
      <section className={regionClass} data-laser-region="job">
        <PlainSection galvo={isGalvo}>
        {!galvoTall && connectionStatus}

        {!isGalvo && <PrintAndCutBanner disabled={isJobActive || startInFlight} />}

        {activeProfile && !isGalvo && !activeFeatures.ruida && activeFeatures.rotary && (
          <RotaryQuickControl
            profile={activeProfile}
            displayUnit={displayUnit}
            disabled={placementLocked || loading}
            onToggle={(rotary_enabled) => {
              void saveProfile({ ...activeProfile, rotary_enabled });
            }}
          />
        )}

        {activeProfile && isGalvo && activeFeatures.galvoRotary && (
          <GalvoRotaryQuickControl
            profile={activeProfile}
            displayUnit={displayUnit}
            connected={isConnected && (bslSession || jczSession)}
            ready={effectiveSessionState === 'ready' && !isJobActive && !startInFlight && !loading}
            framing={bslSession ? bslFrame !== null : continuousFrame !== undefined}
            disabled={placementLocked || loading}
            onSaveProfile={(updated) => {
              void saveProfile(updated);
            }}
            onStopFrame={async () => {
              if (continuousFrame) {
                await finishFraming(continuousFrame.id);
              } else {
                await emergencyStop(t('panels.machine.laser.framing_stopped'));
              }
            }}
          />
        )}

        {/* 3. Progress, then Start or Resume, then Pause and Stop (when connected) */}
        <GalvoCard on={isGalvo && (isConnected || bslCanStop)} title={t('panels.machine.laser.section_job')}>
        {bslSession && effectiveSessionState === 'validating' && !isJobActive && !startInFlight && !bslFrame && (
          <p role="status" className="text-label text-bb-text-muted">{t('workshop.bsl_start')}</p>
        )}
        {bslStatusOnly && isConnected && (
          <p role="note" className="rounded-bb-control bg-bb-track px-2.5 py-2 text-label text-bb-text-soft" data-testid="bsl-status-only">
            {t('dialog.device_settings.bsl_needs_own_settings', { setup: t('dialog.device_settings.bsl_setup') })}
          </p>
        )}
        {bslStatusOnly && checkJobButton}
        {bslStatusOnly && bslCanStop && stopButton}
        {!isJobActive && activeProfile?.galvo && project && (
          <MarkingSummary profile={activeProfile} layers={project.layers} objects={project.objects} />
        )}
        {!isJobActive && !activeProfile?.galvo && activeProfile && project && (
          <GcodeSourceSummary profile={activeProfile} layers={project.layers} objects={project.objects} />
        )}
        {isJobActive && jobProgress?.planned_laser_source && (
          <div className="flex flex-wrap items-center justify-between gap-1" role="status">
            <span className="text-bb-text-muted">{t('panels.machine.laser.planned_source')}</span>
            <strong className="text-bb-text">{t(`controller_choice.galvo_source_${jobProgress.planned_laser_source}`)}</strong>
          </div>
        )}
        {isConnected && activeProfile?.firmware_type === 'grbl' && machineStatus &&
          !machineStatus.position_unavailable && !machineStatus.work_position_unavailable && !activeProfile.rotary_enabled &&
          (machineStatus.work_position?.x < -0.01 || machineStatus.work_position?.y < -0.01) && (
            <p role="note" className="text-label text-bb-text-soft">
              {t('panels.machine.negative_work_position', 'Work position is negative. Check work zero and the selected origin before framing.')}
            </p>
          )}
        {isConnected && <ControllerInputs status={machineStatus} />}
        {hasJob && <JobProgressBar />}
        <GrblPauseNotice pause={jobProgress?.grbl_pause} />
        {(isConnected || bslCanStop) && !bslStatusOnly && (
          <div className="flex flex-col gap-1.5">
            {autoStartSeconds !== null && autoStartPart ? (
              <>
                <p
                  role="status"
                  aria-live="polite"
                  data-testid="auto-start-countdown"
                  className="text-label font-medium text-bb-text tabular-nums"
                >
                  {t('panels.machine.production.auto_start_countdown', {
                    number: autoStartPart.number,
                    wanted: autoStartPart.wanted,
                    seconds: autoStartSeconds,
                  })}
                </p>
                <Button
                  data-testid="auto-start-cancel"
                  tone="cautionSolid"
                  size="hero"
                  className="w-full"
                  onClick={() => useAutoStartStore.getState().stop()}
                >
                  {t('panels.machine.production.auto_start_cancel')}
                </Button>
              </>
            ) : showResume ? (
              <Button
                data-testid="resume-button"
                disabled={!jobCanResume(jobProgress)}
                tone="cautionSolid"
                size="hero"
                className="w-full"
                icon={<Play size={16} weight="fill" aria-hidden />}
                onClick={resumeJob}
              >
                {t('panels.machine.laser.resume')}
              </Button>
            ) : (
              <div className="flex flex-wrap items-stretch gap-1.5">
                {checkJobButton}
                <Button
                  data-testid="start-button"
                  tone="primary"
                  size="hero"
                  className="!h-auto min-h-[38px] flex-1 !whitespace-normal"
                  icon={<Play size={16} weight="fill" aria-hidden />}
                  disabled={!canStart}
                  onClick={() => void handleStart()}
                >
                  {project?.production
                    ? startPartText(t, {
                      number: project.production.parts_done + 1,
                      wanted: project.production.parts_wanted,
                    })
                    : t('panels.machine.laser.start')}
                </Button>
                {canSendToController && (
                  <Button
                    data-testid="send-to-laser-button"
                    wrap
                    className="min-h-[38px]"
                    icon={<Send size={16} aria-hidden />}
                    disabled={!canStart || !project}
                    onClick={() => setShowSendDialog(true)}
                  >
                    {t('panels.machine.laser.send_to_laser')}
                  </Button>
                )}
              </div>
            )}
            <div className="flex flex-wrap gap-1.5" data-testid="job-buttons">
              {pauseAvailable && (
                <Button
                  data-testid="pause-button"
                  fill
                  icon={<Pause size={16} weight="fill" aria-hidden />}
                  disabled={!canPause}
                  onClick={pauseJob}
                >
                  {t('panels.machine.laser.pause')}
                </Button>
              )}
              {stopButton}
            </div>
          </div>
        )}
        {showSelectionOptions && (
          <>
            <Toggle
              testId="cut-selected-graphics-checkbox"
              label={t('agentAccess.cut_selected')}
              checked={jobOptions.cut_selected_graphics}
              disabled={placementLocked || !!autoStartPart}
              onChange={(cut_selected_graphics) => updateJobOptions({ cut_selected_graphics })}
            />
            <Toggle
              testId="use-selection-origin-checkbox"
              label={t('agentAccess.selection_origin')}
              checked={jobOptions.use_selection_origin}
              disabled={placementLocked || !!autoStartPart ||
                (startFrom === 'user_origin' && !!project?.origin_guide && !jobOptions.use_selection_origin)}
              onChange={(use_selection_origin) => updateJobOptions({ use_selection_origin })}
            />
          </>
        )}
        {isLihuiyu && (
          <Toggle
            testId="lihuiyu-pause-between-layers-toggle"
            label={t('panels.machine.laser.pause_between_layers')}
            checked={jobOptions.pause_between_layers ?? false}
            disabled={isJobActive || startInFlight || loading}
            onChange={(pause_between_layers) => updateJobOptions({ pause_between_layers })}
          />
        )}
        </GalvoCard>

        {aliencellWifiSession && isConnected && (
          <>
            <MachineStateBanner
              tone="paused"
              testId="aliencell-wifi-panel-safety-notice"
              icon={<TriangleAlert size={16} />}
              title={t('dialog.device_settings.aliencell_wifi_safety_notice')}
            />
            <div className="flex flex-wrap gap-1.5" data-testid="aliencell-wifi-controls">
              <Button
                data-testid="aliencell-camera-button"
                fill
                disabled={isJobActive || startInFlight || loading}
                onClick={() => void captureAliencellCamera()}
              >
                {t('panels.machine.laser.xtool_v2_camera')}
              </Button>
            </div>
          </>
        )}

        {/* xTool V2 distance measurement and built-in camera snapshot actions. */}
        {xtoolV2Session && isConnected && (
          <div className="flex flex-col gap-1.5" data-testid="xtool-v2-controls">
            <div className="flex flex-wrap gap-1.5">
              {activeFeatures.xtoolV2Measure && (
                <Button
                  data-testid="xtool-v2-measure-button"
                  fill
                  disabled={isJobActive || startInFlight || loading}
                  onClick={() => void xtoolV2Measure()}
                >
                  {t('panels.machine.laser.xtool_v2_measure')}
                </Button>
              )}
              {xtoolV2IsX1 ? (
                <>
                  <Button
                    data-testid="xtool-v2-camera-button"
                    fill
                    disabled={isJobActive || startInFlight || loading}
                    onClick={() => void captureXToolV2Camera(XTOOL_V2_CAMERA_X1_LID)}
                  >
                    {t('panels.machine.laser.xtool_v2_camera_lid')}
                  </Button>
                  <Button
                    data-testid="xtool-v2-camera-head-button"
                    fill
                    disabled={isJobActive || startInFlight || loading}
                    onClick={() => void captureXToolV2Camera(XTOOL_V2_CAMERA_X1_HEAD)}
                  >
                    {t('panels.machine.laser.xtool_v2_camera_head')}
                  </Button>
                </>
              ) : (
                <Button
                  data-testid="xtool-v2-camera-button"
                  fill
                  disabled={isJobActive || startInFlight || loading}
                  onClick={() => void captureXToolV2Camera()}
                >
                  {t('panels.machine.laser.xtool_v2_camera')}
                </Button>
              )}
            </div>
            {xtoolV2NeedsThicknessPrompt && (
              <p
                role="status"
                data-testid="xtool-v2-thickness-prompt"
                className="m-0 text-hint text-bb-warning-fg"
              >
                {t('panels.machine.laser.xtool_v2_thickness_prompt')}
              </p>
            )}
          </div>
        )}

        {/* Marking on a round object that stays still: supported galvo lasers, no rotary. */}
        {showCylinderCorrection && (
          <CylinderCorrectionCard project={project!} profile={activeProfile!} displayUnit={displayUnit}
            disabled={isJobActive || startInFlight} />
        )}

        {/* Generic motorized Z-axis strictly for JCZ and non-G3 BSL profiles (never Gweike G3). */}
        {activeProfile?.galvo?.z_axis?.enabled && activeFeatures.genericGalvoZ && (
          <GalvoZAxisCard
            key={`${activeProfile.id}-${stopCount}`}
            zAxis={activeProfile.galvo.z_axis}
            downwardOnly={activeFeatures.bsl}
            ready={isConnected && (bslSession || jczSession) && effectiveSessionState === 'ready' && !isJobActive && !startInFlight && !loading}
          />
        )}

        {/* The galvo controls in the order a job is set up: focus, where the job lands, then the machine's switches. */}
        {bslProfile?.galvo && (
          <div className="flex flex-col gap-2" data-testid="bsl-console">
            {project && bslProfile.galvo.sources.length > 1 && <BslSourcePass project={project} profileId={bslProfile.id}
              sources={bslProfile.galvo.sources} disabled={isJobActive || startInFlight || loading} />}
            {bslControls && focus.method === 'saved_camera_height' && (
              <BslFocusCard key={JSON.stringify([bslProfile.id, bslProfile.selected_camera_id, stopCount, heightRevision, bslProfile.rotary_enabled,
                bslProfile.galvo.g3_import?.imported_at, bslProfile.galvo.g3_focus_distance,
                focus.lift.axis, focus.lift.halfMmPulses])}
                onSetup={openFocusSetup}
                project={project} sources={bslProfile.galvo.sources}
                ready={effectiveSessionState === 'ready' && !isJobActive && !startInFlight && !loading}
                cameraHeight={!!(bslProfile.galvo.g3_import || bslProfile.galvo.g3_focus_distance)}
                zAxisIndex={focus.lift.axis}
                liftHalfMmPulses={focus.lift.halfMmPulses} />
            )}
            {project && !bslProfile.rotary_enabled && (
              <BslLensField project={project} fieldWidthMm={bslProfile.galvo.field_width_mm}
                fieldHeightMm={bslProfile.galvo.field_height_mm}
                mirrorDistanceMm={bslProfile.galvo.mirror_distance_mm}>
                {bslControls && (!uvFrameBlocked || bslFrame) && <BslFramePreview projectId={project.metadata.project_id}
                  ready={effectiveSessionState === 'ready'} hasArtwork={hasArtwork} stop={emergencyStop} />}
              </BslLensField>
            )}
            <GalvoCard on title={t('panels.machine.laser.section_light_door')}>
              <BslWorkLight key={bslProfile.id + String(isConnected)}
                profileId={bslProfile.id}
                adjustable={!!bslProfile.galvo.g3_source_selector && !bslProfile.galvo.other_bsl_machine}
                syncOnConnect={!bslProfile.galvo.other_bsl_machine}
                connected={bslSession && isConnected}
                ready={bslSession && effectiveSessionState === 'ready'} />
              <BslDoorCheck profileId={bslProfile.id} enabled={!bslProfile.galvo.cover_check_disabled}
                disabled={isJobActive} />
              {comparisonBit != null && bslSession && effectiveSessionState === 'ready' && !isJobActive && (
                <BslInputCheck key={JSON.stringify([bslProfile.id, comparisonBit])} coverInputBit={comparisonBit} />
              )}
            </GalvoCard>
          </div>
        )}
        <FirstUsePanel />

        {(recoverySummary || recoveryError === 'nothing_left') && !hasJob && (() => {
          const reason = recoveryError ?? recoverySummary?.blocker ?? null;
          // Only the saved set's own blocker ends it. A refused check, start
          // or frame shows its line, and Continue stays to try again.
          const blocked = recoverySummary?.blocker != null || recoveryError === 'nothing_left';
          // A set with no name or progress carries only the reason it cannot continue.
          const named = recoverySummary?.project_name != null && recoverySummary.percent_done != null;
          const busy = recoveryPhase !== 'idle' && recoveryPhase !== 'choosing';
          return (
            <div
              className={`${NOTICE_BLOCK} ${MACHINE_STATE_BANNER_TONE_CLASS.paused}`}
              data-testid="continue-job-card"
            >
              <RotateCcw size={16} aria-hidden className="mt-px shrink-0" />
              <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              {named && (
                <span className="font-semibold">
                  {t('panels.machine.continue_job.summary', {
                    name: recoverySummary.project_name,
                    percent: recoverySummary.percent_done,
                  })}
                </span>
              )}
              {reason === 'nothing_left' && <span>{t('panels.machine.continue_job.nothing_left')}</span>}
              {reason && reason !== 'nothing_left' && reason !== 'not_grbl' && (
                <span>{t(`panels.machine.continue_job.blocker.${reason}`)}</span>
              )}
              {recoveryPhase === 'choosing' && (
                <span>{t('panels.machine.continue_job.notice')}</span>
              )}
              <div className="flex flex-wrap items-center gap-1.5">
                {!blocked && recoveryPhase === 'choosing' && (
                  <Button fill onClick={() => void startHere()}>
                    {t('panels.machine.continue_job.start_here')}
                  </Button>
                )}
                {!blocked && recoveryPhase !== 'choosing' && named && isConnected && (
                  <Button
                    tone="primary"
                    fill
                    disabled={busy || loading}
                    onClick={() => void beginContinue()}
                  >
                    {recoveryPhase === 'homing'
                      ? t('panels.machine.continue_job.homing')
                      : t('panels.machine.continue_job.continue')}
                  </Button>
                )}
                {!blocked && recoveryPhase !== 'choosing' && named && !isConnected && (
                  <span>{t('panels.machine.continue_job.connect_first')}</span>
                )}
                <Button onClick={() => void discardRecovery()}>
                  {t('panels.machine.continue_job.discard')}
                </Button>
              </div>
              </div>
            </div>
          );
        })()}

        {lastJobFailure && !hasJob && (
          <div
            className={`${NOTICE_BLOCK} ${MACHINE_STATE_BANNER_TONE_CLASS.alarm}`}
            data-testid="last-job-failure"
            role="alert"
          >
            <TriangleAlert size={16} aria-hidden className="mt-px shrink-0" />
            <span className="min-w-0 flex-1 self-center">
              {t('panels.machine.job_progress.last_failure', { message: lastJobFailure })}
            </span>
            <Button tone="quiet" className="-my-1" onClick={dismissJobFailure}>
              {t('notifications.dismiss')}
            </Button>
          </div>
        )}

        </PlainSection>

        {/* Overrides while a job runs */}
        {isJobActive && capabilities?.can_adjust_overrides === true && <OverrideControls />}

        {isConnected && uvFrameBlocked && !isJobActive && (
          <p role="status" className="text-hint text-bb-text-muted">{t('errors.uv_frame_disabled')}</p>
        )}

        {/* 4. Frame: Finish Framing during a continuous frame, the frame controls with no job */}
        {((isConnected && continuousFrame) || showFrameControls) && (
          <SectionCard galvo={isGalvo} title={t('panels.machine.laser.frame')} actions={frameActions}>
        {!continuousFrame && !frameTarget && (
          <p role="status" className="text-hint text-bb-text-muted">
            {t(frameSelectedOnly ? 'errors.frame_nothing_selected' : 'errors.frame_no_artwork')}
          </p>
        )}
        {isConnected && continuousFrame && (
          <>
            {/* A galvo frame follows the artwork and the shape chosen here. */}
            {liveFrame && frameModeControl(continuousFrame.finishing)}
            {liveFrame && frameSelectionToggle(continuousFrame.finishing)}
            {liveFrame && !continuousFrame.finishing && (
              <p
                role="status"
                data-testid="galvo-live-frame-hint"
                className="m-0 text-hint text-bb-text-muted"
              >
                {t('panels.machine.laser.galvo_live_frame_hint')}
              </p>
            )}
            {liveFrame && frameNotice && (
              <p role="alert" className="text-bb-warning-fg">{frameNotice}</p>
            )}
          </>
        )}

        {showFrameControls && (
          <>
            {activeFeatures.grbl && activeProfile && project && !activeProfile.rotary_enabled && !isAbsoluteStart &&
              !(startFrom === 'user_origin' && project.origin_guide && jobOptions.use_selection_origin) && (
              <FramePlacement project={project} selection={frameSelectedOnly ? selectedObjectIds : null}
                status={machineStatus} scale={inchReports ? 25.4 : 1} profile={activeProfile} powered={laserOnFramingArmed} />
            )}
            {activeFeatures.grbl && !machineCoordinatesValid && laserOnFramingArmed && (
              <div className="text-hint text-bb-warning-fg">{t('errors.frame_position_unverified')}</div>
            )}
            {frameModeControl(!canFrame)}
            <NumberInput
              wrapLabel
              label={labelWithUnit(t('panels.machine.laser.frame_speed_label'), speedUnitLabel(displayUnit, speedTimeUnit))}
              value={speedInputValue(frameSpeed, displayUnit, speedTimeUnit)}
              onChange={(value) => setFrameSpeed(displaySpeedToMmMin(value, displayUnit, speedTimeUnit))}
              min={speedInputValue(1, displayUnit, speedTimeUnit)}
              max={speedInputValue(10000, displayUnit, speedTimeUnit)}
              step={speedStepForUnit(displayUnit, speedTimeUnit)}
              disabled={!canConfigureFrame || frameConfirm}
              inputWidthClassName="w-24"
            />
            {frameSelectionToggle(!canConfigureFrame || frameConfirm)}
            <Tooltip label={t('panels.machine.laser.laser_on_frame_warning')}>
              <div>
                <span id={laserFrameWarningId} className="sr-only">
                  {t('panels.machine.laser.laser_on_frame_warning')}
                </span>
                <Toggle
                  asSwitch
                  label={t('panels.machine.laser.frame_laser_label')}
                  testId="laser-frame-toggle"
                  describedBy={laserFrameWarningId}
                  // Red label while framing will fire the laser, as the old row was.
                  className={laserOnFramingArmed ? '[&>span:first-child]:text-bb-error-fg' : ''}
                  checked={!laserOffFrameOnly && (profileLaserOnFraming || laserFrameRequested)}
                  disabled={laserOffFrameOnly || !canConfigureFrame || frameConfirm || profileLaserOnFraming}
                  onChange={setLaserFrameRequested}
                />
              </div>
            </Tooltip>
            {project && hasVisibleFramingSource && (
              <GcodeVisibleFrameNotice
                profile={activeProfile ?? null}
                layers={project.layers}
                objects={project.objects}
                useVisibleSource={useVisibleFramingSource}
                onUseVisibleSourceChange={setUseVisibleFramingSource}
                disabled={!canConfigureFrame || frameConfirm}
              />
            )}
          </>
        )}

        {showFrameControls && frameConfirm && (
          <MachineStateBanner
            tone={frameLaserOnConfirm ? 'alarm' : 'paused'}
            testId="frame-warning"
            icon={<TriangleAlert size={16} />}
            title={
              frameLaserOnConfirm
                ? t('panels.machine.laser.laser_on_frame_warning')
                : t('panels.machine.laser.frame_warning')
            }
          />
        )}
          </SectionCard>
        )}

        {hasControllerStorage && (
          <RuidaControllerFilesPanel
            disabled={isJobActive || startInFlight || loading || !isIdleState}
            refreshSignal={ruidaFilesRefreshKey}
            onJobStarted={(progress) => {
              useMachineStore.setState({ jobProgress: progress, sessionState: SESSION_RUNNING });
            }}
          />
        )}
      </section>
  );

  // 6. Options: Show Last Position, Optimization and Save GCode.
  const actionsRegion = (
      <section className={regionClass} data-laser-region="actions">
        <SectionCard galvo={isGalvo} title={t('dialog.grid_array.section_options')}>
        {!isGalvo && (
          <div className="flex min-h-8 items-center justify-between gap-3">
            <span className="text-bb-text-muted">{t('panels.machine.laser.show_last_position')}</span>
            <ToggleSwitch
              testId="show-last-position-button"
              aria-label={t('panels.machine.laser.show_last_position')}
              active={showLastPosition}
              disabled={isConnected && !capabilities?.reports_absolute_position}
              onClick={toggleShowLastPosition}
            />
          </div>
        )}
        {!bslStatusOnly && <ProductionRunBox disabled={isJobActive || startInFlight} />}
        <div className="flex flex-wrap justify-center gap-1.5">
          <Button
            data-testid="optimization-settings-button"
            wrap
            icon={<SlidersHorizontal size={16} aria-hidden />}
            onClick={openOptimizationDialog}
            disabled={showOptDialog}
          >
            {t('panels.machine.laser.optimization')}
          </Button>
          {/* Save machine file: matches the active controller (G-code, Ruida .rd, or experimental offline DSP/HPGL) */}
          {project && activeProfile && !isConnected && !isJobActive && (
            <DeviceFileTransfer
              projectModifiedAt={project.metadata.modified_at}
              profile={activeProfile}
              projectId={project.metadata.project_id}
              options={sessionJobOptions(jobOptions, selectedObjectIds)}
            />
          )}
          {project && machineFileExport && (isConnected || machineFileExport.kind !== 'gcode') && (
            <Button
              data-testid={machineFileExport.kind === 'gcode' ? 'save-gcode-button' : 'save-machine-file-button'}
              wrap
              icon={<FileCode size={16} aria-hidden />}
              onClick={() => void handleSaveMachineFile()}
            >
              {t(machineFileExport.buttonLabelKey)}
            </Button>
          )}
        </div>
        </SectionCard>

        {/* Optimization modal edits a local draft and persists only on OK. */}
        {showOptDialog && (
          <MovableResizableDialogFrame
            title={t('panels.machine.laser.optimization_settings')}
            titleId="optimization-dialog-title"
            agentControls={optimizationControls}
            testId="optimization-modal"
            initialWidth={560}
            initialHeight={720}
            minWidth={480}
            minHeight={520}
            onRequestClose={handleOptimizationCancel}
            closeOnBackdropClick
            footer={
              <DialogFooter>
                <DialogButton onClick={handleOptimizationCancel}>{t('common.cancel')}</DialogButton>
                <DialogButton
                  tone="primary"
                  onClick={() => {
                    void handleOptimizationOk();
                  }}
                >
                  {t('common.ok')}
                </DialogButton>
              </DialogFooter>
            }
          >
            <div className="min-h-0 flex-1 overflow-y-auto p-3 space-y-3">
              <div className="flex items-center justify-end">
                <CheckboxRow
                  testId="optimization-enabled"
                  label={t('common.enable')}
                  checked={optimizationDraft.enabled}
                  onChange={(v) => updateOptimizationDraft({ enabled: v })}
                />
              </div>
              {/* Group: Order by */}
              <fieldset className="space-y-1">
                <legend className={OPTIMIZATION_LEGEND}>
                  {t('panels.machine.laser.optimization_order_by')}
                </legend>
                <CheckboxRow
                  testId="order-by-layer"
                  label={t('panels.machine.laser.optimization_layer')}
                  checked={optimizationDraft.ordering.includes(ORDER_KEY_LAYER)}
                  onChange={(v) => setDraftOrderKey(ORDER_KEY_LAYER, v)}
                />
                <CheckboxRow
                  testId="order-by-group"
                  label={t('panels.machine.laser.optimization_group')}
                  checked={optimizationDraft.ordering.includes(ORDER_KEY_GROUP)}
                  onChange={(v) => setDraftOrderKey(ORDER_KEY_GROUP, v)}
                />
                <CheckboxRow
                  testId="order-by-priority"
                  label={t('panels.machine.laser.optimization_priority')}
                  checked={optimizationDraft.ordering.includes(ORDER_KEY_PRIORITY)}
                  onChange={(v) => setDraftOrderKey(ORDER_KEY_PRIORITY, v)}
                />
              </fieldset>

              {/* Group: Within each */}
              <fieldset className="space-y-1">
                <legend className={OPTIMIZATION_LEGEND}>
                  {t('panels.machine.laser.optimization_within_each')}
                </legend>
                <CheckboxRow
                  testId="inner-first"
                  label={t('panels.machine.laser.cut_inner_shapes_first')}
                  checked={optimizationDraft.inner_first}
                  onChange={(v) => updateOptimizationDraft({ inner_first: v })}
                />
                <Select
                  testId="direction-order-select"
                  label={t('panels.machine.laser.direction')}
                  value={optimizationDraft.direction_order}
                  onChange={(value) =>
                    updateOptimizationDraft({ direction_order: value as DirectionOrder })
                  }
                  options={DIRECTION_ORDER_OPTIONS.map(({ value, key }) => ({ value, label: t(key) }))}
                />
                <CheckboxRow
                  testId="choose-best-start"
                  label={t('panels.machine.laser.choose_best_starting_point')}
                  checked={optimizationDraft.choose_best_start}
                  onChange={(v) => updateOptimizationDraft({ choose_best_start: v })}
                />
                <CheckboxRow
                  testId="choose-corners"
                  label={t('panels.machine.laser.choose_corners_if_possible')}
                  checked={optimizationDraft.choose_corners}
                  onChange={(v) => updateOptimizationDraft({ choose_corners: v })}
                  disabled={!optimizationDraft.choose_best_start}
                />
                <CheckboxRow
                  testId="choose-best-direction"
                  label={t('panels.machine.laser.choose_best_direction')}
                  checked={optimizationDraft.choose_best_direction}
                  onChange={(v) => updateOptimizationDraft({ choose_best_direction: v })}
                />
              </fieldset>

              {/* Group: Travel */}
              <fieldset className="space-y-1">
                <legend className={OPTIMIZATION_LEGEND}>
                  {t('panels.machine.laser.travel')}
                </legend>
                <CheckboxRow
                  testId="reduce-travel"
                  label={t('panels.machine.laser.reduce_travel_moves')}
                  checked={optimizationDraft.reduce_travel}
                  onChange={(v) => updateOptimizationDraft({ reduce_travel: v })}
                />
                <CheckboxRow
                  testId="hide-backlash"
                  label={t('panels.machine.laser.hide_backlash')}
                  checked={optimizationDraft.hide_backlash}
                  onChange={(v) => updateOptimizationDraft({ hide_backlash: v })}
                />
                <CheckboxRow
                  testId="reduce-direction-changes"
                  label={t('panels.machine.laser.reduce_direction_changes')}
                  checked={optimizationDraft.reduce_direction_changes}
                  onChange={(v) => updateOptimizationDraft({ reduce_direction_changes: v })}
                />
              </fieldset>

              {/* Group: Cleanup */}
              <fieldset className="space-y-1">
                <legend className={OPTIMIZATION_LEGEND}>
                  {t('panels.machine.laser.cleanup')}
                </legend>
                <CheckboxRow
                  testId="remove-overlapping"
                  label={t('panels.machine.laser.remove_overlapping_lines')}
                  checked={optimizationDraft.remove_overlapping}
                  onChange={(v) => updateOptimizationDraft({ remove_overlapping: v })}
                />
                <CheckboxRow
                  testId="cut-shared-edges"
                  label={t('panels.machine.laser.shared_edges')}
                  checked={optimizationDraft.cut_shared_edges ?? false}
                  onChange={(v) => updateOptimizationDraft({ cut_shared_edges: v })}
                />
                {optimizationDraft.remove_overlapping && (
                  <label className="flex min-h-8 items-center justify-between gap-3 pl-5 text-label">
                    <span className="text-bb-text-muted">
                      {labelWithUnit(
                        t('panels.machine.laser.tolerance_mm'),
                        lengthUnitLabel(displayUnit),
                      )}
                    </span>
                    <NumberStepper
                      data-testid="remove-overlap-tolerance"
                      value={roundDisplayLength(
                        mmToDisplay(optimizationDraft.remove_overlap_tolerance_mm, displayUnit),
                        displayUnit,
                      )}
                      onChange={(e) => {
                        // The previous `Number(value) || 0.05` coerced an
                        // explicit 0 back to 0.05 because 0 is falsy,
                        // making the control unable to express the
                        // exact-zero tolerance the backend supports
                        // (`dedupe::remove_near_duplicates` treats 0 as
                        // "flag on but no-op").
                        //
                        // Two distinct invalid-input cases:
                        //   1. Empty string — user has cleared the field
                        //      mid-edit. `Number('')` is 0 (!), so we
                        //      filter it by string first to avoid
                        //      committing a phantom 0.
                        //   2. NaN — non-numeric input; ignore.
                        // Everything else (including a negative value
                        // that the stepper's `min={0}` will visually
                        // clamp) flows through.
                        const raw = e.target.value;
                        if (raw === '') return;
                        const parsed = Number(raw);
                        if (!Number.isFinite(parsed)) return;
                        updateOptimizationDraft({
                          remove_overlap_tolerance_mm: displayToMm(parsed, displayUnit),
                        });
                      }}
                      step={lengthStep(displayUnit, 0.01, 0.001)}
                      min={0}
                      className={OPTIMIZATION_NUMBER}
                    />
                  </label>
                )}
              </fieldset>

              {/* Group: Output positioning (unchanged surface, rewired path) */}
              <fieldset className="space-y-1">
                <legend className={OPTIMIZATION_LEGEND}>
                  {t('panels.machine.laser.output')}
                </legend>
                <div>
                  <Toggle
                    testId="start-point-checkbox"
                    label={t('panels.machine.laser.custom_start_point')}
                    checked={
                      optimizationDraft.start_point_x != null &&
                      optimizationDraft.start_point_y != null
                    }
                    onChange={(checked) => {
                      if (checked) {
                        updateOptimizationDraft({ start_point_x: 0, start_point_y: 0 });
                      } else {
                        updateOptimizationDraft({ start_point_x: null, start_point_y: null });
                      }
                    }}
                  />
                  {optimizationDraft.start_point_x != null &&
                    optimizationDraft.start_point_y != null && (
                      <div className="mt-1 flex items-center gap-1.5 pl-5">
                        <NumberStepper
                          data-testid="start-point-x"
                          value={roundDisplayLength(
                            mmToDisplay(optimizationDraft.start_point_x, displayUnit),
                            displayUnit,
                          )}
                          onChange={(e) =>
                            updateOptimizationDraft({
                              start_point_x: displayToMm(Number(e.target.value) || 0, displayUnit),
                            })
                          }
                          step={lengthStep(displayUnit, 1, 0.05)}
                          className={OPTIMIZATION_NUMBER}
                          placeholder={labelWithUnit('X', lengthUnitLabel(displayUnit))}
                        />
                        <NumberStepper
                          data-testid="start-point-y"
                          value={roundDisplayLength(
                            mmToDisplay(optimizationDraft.start_point_y, displayUnit),
                            displayUnit,
                          )}
                          onChange={(e) =>
                            updateOptimizationDraft({
                              start_point_y: displayToMm(Number(e.target.value) || 0, displayUnit),
                            })
                          }
                          step={lengthStep(displayUnit, 1, 0.05)}
                          className={OPTIMIZATION_NUMBER}
                          placeholder={labelWithUnit('Y', lengthUnitLabel(displayUnit))}
                        />
                        <span className="shrink-0 text-label text-bb-text-muted">
                          {lengthUnitLabel(displayUnit)}
                        </span>
                      </div>
                    )}
                </div>
                {!isGalvo && <div>
                  <Select
                    testId="finish-position-select"
                    label={t('panels.machine.laser.finish_position')}
                    value={optimizationDraft.finish_position}
                    onChange={(value) => {
                      const val = value as FinishPosition;
                      if (val === 'custom_xy') {
                        updateOptimizationDraft({ finish_position: val, finish_x: 0, finish_y: 0 });
                      } else {
                        updateOptimizationDraft({
                          finish_position: val,
                          finish_x: null,
                          finish_y: null,
                        });
                      }
                    }}
                    options={FINISH_POSITION_OPTIONS.map(({ value, key }) => ({ value, label: t(key) }))}
                  />
                  {optimizationDraft.finish_position === 'custom_xy' && (
                    <div className="mt-1 flex items-center gap-1.5">
                      <NumberStepper
                        data-testid="finish-x"
                        value={roundDisplayLength(
                          mmToDisplay(optimizationDraft.finish_x ?? 0, displayUnit),
                          displayUnit,
                        )}
                        onChange={(e) =>
                          updateOptimizationDraft({
                            finish_x: displayToMm(Number(e.target.value) || 0, displayUnit),
                          })
                        }
                        step={lengthStep(displayUnit, 1, 0.05)}
                        className={OPTIMIZATION_NUMBER}
                        placeholder={labelWithUnit('X', lengthUnitLabel(displayUnit))}
                      />
                      <NumberStepper
                        data-testid="finish-y"
                        value={roundDisplayLength(
                          mmToDisplay(optimizationDraft.finish_y ?? 0, displayUnit),
                          displayUnit,
                        )}
                        onChange={(e) =>
                          updateOptimizationDraft({
                            finish_y: displayToMm(Number(e.target.value) || 0, displayUnit),
                          })
                        }
                        step={lengthStep(displayUnit, 1, 0.05)}
                        className={OPTIMIZATION_NUMBER}
                        placeholder={labelWithUnit('Y', lengthUnitLabel(displayUnit))}
                      />
                      <span className="shrink-0 text-label text-bb-text-muted">
                        {lengthUnitLabel(displayUnit)}
                      </span>
                    </div>
                  )}
                </div>}
              </fieldset>
            </div>
          </MovableResizableDialogFrame>
        )}

        {/* Rarely used, so last on a galvo. */}
      </section>
  );

  // 8. Placement (the "Machine" card on a galvo, first in a tall galvo panel).
  const machineRegion = (
      <section
        className={galvoTall ? `order-first ${regionClass}` : regionClass}
        data-laser-region="machine"
      >
        <SectionCard
          galvo={isGalvo}
          title={isGalvo ? t('dialog.device_settings.tab_machine') : t('panels.machine.laser.section_placement')}
        >
        <div className="flex items-center gap-1.5">
          <Tooltip label={isConnected ? [activeProfile?.name, t('panels.machine.laser.profile_select_connected_title')].filter(Boolean).join(' · ') : ''}>
            <div className="bb-machine-profile flex min-w-0 flex-1 flex-col [&_button:disabled]:pointer-events-none" data-testid="devices-row"
              role="group" aria-label={t('panels.machine.laser.profile_select')} tabIndex={isConnected ? 0 : undefined}>
              <Select
                label={t('panels.machine.laser.profile_select')}
                wrapLabel
                testId="profile-select"
                value={activeProfileId ?? ''}
                options={[
                  { value: '', label: t('panels.machine.laser.no_machine') },
                  ...profiles.map((profile) => ({ value: profile.id, label: profile.name })),
                ]}
                disabled={profiles.length === 0 || isConnected || loading}
                onChange={(value) => {
                  void setActiveProfile(value === '' ? null : value);
                }}
                selectClassName="min-w-0 max-w-[146px] flex-1 overflow-hidden"
              />
            </div>
          </Tooltip>
          <ToolButton
            data-testid="devices-button"
            tone="quiet"
            label={t('panels.machine.laser.manage_machine_profiles')}
            icon={<Settings size={16} aria-hidden />}
            onClick={() => setShowDevicesDialog(true)}
          />
        </div>

        {activeProfile && galvoLensSlots.length >= 1 && (
          <div data-testid="galvo-lens-quick-selector">
            <Select
              label={t('panels.machine.laser.lens_slot_label')}
              wrapLabel
              testId="galvo-lens-slot-select"
              value={activeLensSlotId}
              options={[
                ...(activeLensSlotId === ''
                  ? [{ value: '', label: t('panels.machine.laser.lens_slot_custom') }]
                  : []),
                ...galvoLensSlots.map((slot) => ({
                  value: slot.id,
                  label: `${slot.name} (${slot.field_width_mm} × ${slot.field_height_mm} mm)`,
                })),
              ]}
              disabled={placementLocked || loading || bslFrame !== null || continuousFrame !== undefined ||
                lensSwitchBusy || crosshairBusy || crosshairFraming || (jczSession && sessionState !== 'disconnected')}
              onChange={handleSelectLensSlot}
              selectClassName="min-w-0 max-w-[180px] flex-1 overflow-hidden"
            />
          </div>
        )}

        {galvoTall && connectionStatus}

        {/* 10. Start From. A galvo marks where the job is drawn, so this only
            shows there when the project is set to something else and needs fixing. */}
        {(!isGalvo || !isAbsoluteStart) && <>
        <Select
          wrapLabel
          label={t('panels.machine.laser.start_from_label')}
          value={startFrom}
          options={START_FROM_OPTIONS.map((opt) => ({ value: opt.value, label: t(opt.labelKey) }))}
          disabled={rotaryLocksStartFrom || placementLocked}
          onChange={(value) => void setStartFrom(value as StartFromMode)}
          selectClassName={PLACEMENT_SELECT_CLASS}
        />

        <div
          data-testid="start-from-status"
          role="status"
          className="flex flex-col gap-1.5 rounded-bb-control bg-bb-track px-2.5 py-2 text-bb-text-muted"
        >
          {rotaryLocksStartFrom && (
            <div data-testid="start-from-rotary-note" className="text-bb-text">
              {t('panels.machine.laser.start_from_rotary_note')}
            </div>
          )}
          <div className="flex items-center gap-3">
            <div className="min-w-0 flex-1">
              {!isGalvo && <div className="mb-1 font-medium text-bb-text">
                <span>{t('panels.machine.laser.job_origin')}</span>
                {!isAbsoluteStart && <span className="text-bb-text-soft"> · {anchorLabels[jobOrigin]}</span>}
              </div>}
              <p className="m-0 text-bb-text-soft">{isGalvo
                ? t('panels.machine.laser.galvo_absolute', { mode: t('panels.machine.laser.start_from.absolute_coords') })
                : isRuida && startFrom === 'user_origin'
                  ? t('panels.machine.laser.start_from_status.ruida_user_origin')
                  : isRuida && startFrom === 'current_position'
                    ? t('panels.machine.laser.start_from_status.ruida_current_position')
                    : t(START_FROM_STATUS_KEYS[startFrom])}</p>
            </div>
            {!isGalvo && !isAbsoluteStart && (
              <JobOriginPicker
                value={jobOrigin}
                disabled={placementLocked}
                onChange={(anchor) => void setJobOrigin(anchor)}
                labels={{ group: t('panels.machine.laser.job_origin'), anchors: anchorLabels }}
              />
            )}
          </div>
          {!isGalvo && !isRuida && startFrom === 'user_origin' && (
            <div className="flex flex-wrap items-center gap-2">
              <span className={`min-w-0 flex-auto ${project?.user_origin ? 'text-bb-success-fg' : 'text-bb-warning-fg'}`}>
                {project?.user_origin
                  ? t('panels.machine.laser.user_origin_saved', {
                      x: project.user_origin[0].toFixed(1),
                      y: project.user_origin[1].toFixed(1),
                    })
                  : t('panels.machine.laser.user_origin_not_set')}
              </span>
              <Button
                tone="tint"
                disabled={!canUseMotionControls || placementLocked || loading}
                onClick={() => void setWorkOrigin()}
              >
                {t('panels.machine.laser.set_user_origin_here')}
              </Button>
            </div>
          )}
          <Button
            tone="quiet"
            icon={<ArrowUpRight size={14} aria-hidden />}
            className="-ml-2.5 self-start"
            onClick={() => {
              void appService.openExternalUrl(positioningHelpUrl(i18n.resolvedLanguage));
            }}
          >
            {t('panels.machine.laser.positioning_help')}
          </Button>
        </div>
        </>}
          {project && (project.origin_guide || (startFrom === 'user_origin' && activeFeatures.grbl &&
            activeFeatures.driver !== 'laser_pecker' && !activeProfile?.rotary_enabled && !remotePlacement)) && (
            <OriginGuide project={project} selection={selectedObjectIds}
              disabled={placementLocked || remotePlacement || (!project.origin_guide && jobOptions.use_selection_origin)}
              onChange={(id) => void setOriginGuide(id)} />
          )}
        </SectionCard>
      </section>
  );

  return (
    <div
      className={
        wide
          ? 'bb-bottom-laser text-label'
          : isGalvo
            ? 'flex flex-col gap-2 px-3 py-2.5 text-label'
            : 'flex flex-col pb-1 text-label'
      }
    >
      <LumosMonitor />
      {jobRegion}
      {/* A galvo keeps Options before its Machine card; gantry machines put Placement before Options. */}
      {isGalvo ? <>{actionsRegion}{machineRegion}</> : <>{machineRegion}{actionsRegion}</>}

      {/* Preflight dialog */}
      {showPreflightDialog && preflightReport && (
        <PreflightDialog
          report={preflightReport}
          onClose={closePreflightDialog}
          busy={preflightActionBusy}
          onApplyOverscan={handleApplyRecommendedOverscan}
          onReduceSpeed={handleApplyRecommendedSpeed}
          onContinue={preflightOnly ? undefined : () => void handleContinueAfterAdvisories()}
          startFrom={startFrom}
        />
      )}

      {/* Ruida Send to Laser dialog */}
      {showSendDialog && canSendToController && (
        <RuidaSendJobDialog
          defaultProjectName={project?.metadata?.project_name}
          jobOptions={sessionJobOptions(jobOptions, selectedObjectIds)}
          onClose={() => setShowSendDialog(false)}
          onSent={() => setRuidaFilesRefreshKey((value) => value + 1)}
        />
      )}

      {/* Devices dialog */}
      {showDevicesDialog && <DeviceSettingsDialog
        initialSetup={deviceSetup} onClose={() => setShowDevicesDialog(false)} />}
    </div>
  );
}


export function LaserPanel() {
  useEffect(() => productionPanel.register(() => true), []);
  const enabled = useRemoteHostStore((s) => s.enabled);
  const { orientation } = usePanelHost();
  const isGalvo = useActiveMachineIsGalvo();
  // Line up with the panel below: tall sections are inset 14px (a galvo's cards 12px);
  // the wide layout's regions sit in its 8px bar padding.
  const inset = orientation === 'wide' ? 'px-2' : !enabled && isGalvo ? 'px-3' : 'px-3.5';
  return <div className="flex min-w-0 flex-col gap-3">
    <div className={`flex flex-col gap-1 pt-2.5 ${inset}`} data-testid="laser-connection-block">
      <LaserConnectionMode />
    </div>
    {enabled ? <div className={`pb-3 ${inset}`}><RemoteHostPanel /></div> : <LocalLaserPanel />}
  </div>;
}
