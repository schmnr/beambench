import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useCallback, useEffect, useRef, useState, type PointerEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowDown,
  ArrowUp,
  Cable,
  ChevronRight,
  Crosshair,
  Flag,
  Flame,
  Focus,
  Group,
  MachineHome,
  MapPin,
  Navigation,
  RefreshCw,
  RotateCcw,
  Save,
  Settings,
  Square,
  Trash2,
  TriangleAlert,
  Unlock,
  X,
} from '../../icons';
import type { SavedPosition } from '../../types/commands';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { reportedPosition } from '../../utils/workspaceCoordinates';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { NumberInput } from '../shared/NumberInput';
import { NumberStepper } from '../shared/NumberStepper';
import { TextInput } from '../shared/TextInput';
import { Button } from '../shared/Button';
import { ToolButton } from '../shared/ToolButton';
import { IconButton } from '../shared/IconButton';
import { Tooltip } from '../shared/Tooltip';
import { Section } from '../shared/Panel';
import { Readout } from '../shared/Readout';
import { Toggle } from '../shared/Toggle';
import { SegmentedControl } from '../shared/SegmentedControl';
import { RequestOutputOffButton } from './RequestOutputOffButton';
import { StatusDisplay } from './StatusDisplay';
import { ControllerInputs } from './ControllerStatus';
import { MachineStateBanner } from './MachineStateBanner';
import { JogDial, type JogDirection } from './JogDial';
import { STATE_TONE_DOT_CLASS, useMachineTone } from './stateColors';
import { focusCapabilities } from './focusCapabilities';
import { moveLaserToSelection } from '../../commands/arrangeActions';
import {
  backendErrorMessage,
  backendErrorReportContext,
  wrapBackendError,
} from '../../i18n/errors';
import type { FeedbackSourceContext } from '../../types/feedback';
import {
  mmToDisplay,
  displayToMm,
  roundDisplayLength,
  lengthStep,
  lengthUnitLabel,
  labelWithUnit,
  type DisplayUnit,
} from '../../utils/lengthUnits';
import {
  speedInputValue,
  displaySpeedToMmMin,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import { useAppStore } from '../../stores/appStore';
import { usePanelHost } from '../../panels';

const STEP_SIZES = [0.1, 1, 10, 100] as const;
const STEP_SIZES_IN = [0.005, 0.05, 0.5, 2] as const;
const HELD_STEP_MM = 2;
const HELD_POLL_MS = 75;
const HOLD_DELAY_MS = 250;
const SHOW_CONNECTION_PREVIEW =
  (import.meta as unknown as { env?: { DEV?: boolean } }).env?.DEV === true;

/** Remembers whether the owner left Saved positions open ('1') or closed ('0'). */
export const SAVED_POSITIONS_OPEN_KEY = 'beambench.movePanel.savedPositionsOpen';
function storedSavedPositionsOpen(): boolean | null {
  try {
    const value = localStorage.getItem(SAVED_POSITIONS_OPEN_KEY);
    return value === '1' ? true : value === '0' ? false : null;
  } catch {
    return null;
  }
}

/** Held Hold to Fire: solid amber over the caution tone. */
const FIRE_HELD = '!bg-bb-warning !text-bb-on-warning !shadow-none animate-pulse motion-reduce:animate-none';

type JogVector = { x: number; y: number; z?: number };

type JogPress = { pointerId: number } & (
  | { kind: 'step'; vector: JogVector }
  | { kind: 'waiting'; timer: number }
  | { kind: 'continuous'; timer?: number }
);

const JOG_VECTORS: Record<JogDirection, JogVector> = {
  northwest: { x: -1, y: 1 },
  up: { x: 0, y: 1 },
  northeast: { x: 1, y: 1 },
  left: { x: -1, y: 0 },
  right: { x: 1, y: 0 },
  southwest: { x: -1, y: -1 },
  down: { x: 0, y: -1 },
  southeast: { x: 1, y: -1 },
};

function positionText(
  pos: { x: number; y: number; z?: number | null } | null | undefined,
  showZ: boolean,
  displayUnit: 'mm' | 'inches',
) {
  if (!pos) return '--';
  const unit = lengthUnitLabel(displayUnit);
  const x = roundDisplayLength(mmToDisplay(pos.x, displayUnit), displayUnit);
  const y = roundDisplayLength(mmToDisplay(pos.y, displayUnit), displayUnit);
  const zPart = showZ
    ? `, Z ${roundDisplayLength(mmToDisplay(Number(pos.z ?? 0), displayUnit), displayUnit)}`
    : '';
  return `X ${x}, Y ${y}${zPart} ${unit}`;
}

function isJobActive(state: string | undefined) {
  return (
    state === 'preparing' || state === 'ready_to_run' || state === 'running' || state === 'paused'
  );
}

function axisReadout(value: number | undefined, displayUnit: 'mm' | 'inches') {
  if (value === undefined) return '--';
  const converted = mmToDisplay(value, displayUnit);
  return displayUnit === 'inches' ? converted.toFixed(4) : converted.toFixed(2);
}

/** Two equal buttons to a row, one when the panel is too narrow for their words. */
const BUTTON_PAIRS = 'grid grid-cols-[repeat(auto-fit,minmax(min(100%,7.5rem),1fr))] gap-1.5';

/** A Go to position field with its axis inside. `step` is [mm, inches]. */
function AxisField({ axis, value, onChange, unit, step }: {
  axis: string;
  value: number;
  onChange: (mm: number) => void;
  unit: DisplayUnit;
  step: [number, number];
}) {
  return (
    // Inches show four decimals, so they need a wider field.
    <div className={`relative flex-1 ${unit === 'mm' ? 'min-w-[4.5rem]' : 'min-w-[6rem]'}`}>
      <span aria-hidden="true" className="pointer-events-none absolute left-2 top-1/2 z-10 -translate-y-1/2 text-label text-bb-text-muted">
        {axis}
      </span>
      <NumberStepper
        aria-label={labelWithUnit(axis, lengthUnitLabel(unit))}
        value={roundDisplayLength(mmToDisplay(value, unit), unit)}
        onChange={(event) => onChange(displayToMm(Number(event.target.value), unit))}
        step={lengthStep(unit, ...step)}
        containerClassName="w-full"
        className="h-bb-control w-full rounded-bb-control border border-bb-control-border bg-bb-input pl-5 text-right text-label tabular-nums text-bb-text transition-colors hover:border-bb-text-muted"
      />
    </div>
  );
}

export function MovePanel(): React.ReactElement {
  const { orientation } = usePanelHost();
  const wide = orientation === 'wide';
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const setOptimization = useProjectStore((s) => s.setOptimization);
  const sessionState = useMachineStore((s) => s.sessionState);
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const workPosition = useMachineStore((s) => reportedPosition(s, 'work_position'));
  const controllerPosition = useMachineStore((s) => reportedPosition(s, 'machine_position'));
  const [alternateReadout, setAlternateReadout] = useState(false);
  const machineCoordinatesValid = useMachineStore((s) => s.machineCoordinatesValid);
  const connectionPreview = useMachineStore((s) => s.connectionPreview);
  const capabilities = useMachineStore((s) => s.capabilities);
  const jobProgress = useMachineStore((s) => s.jobProgress);
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const refreshStatus = useMachineStore((s) => s.refreshStatus);
  const refreshSessionState = useMachineStore((s) => s.refreshSessionState);
  const loadProfiles = useMachineStore((s) => s.loadProfiles);
  const home = useMachineStore((s) => s.home);
  const unlock = useMachineStore((s) => s.unlock);
  const probeAutofocus = useMachineStore((s) => s.probeAutofocus);
  const setWorkOrigin = useMachineStore((s) => s.setWorkOrigin);
  const resetWorkOrigin = useMachineStore((s) => s.resetWorkOrigin);
  const setConnectionPreview = useMachineStore((s) => s.setConnectionPreview);
  const jogDistance = useUiStore((s) => s.moveWindowJogDistanceMm);
  const setJogDistance = useUiStore((s) => s.setMoveWindowJogDistanceMm);
  const moveFeedRate = useUiStore((s) => s.moveWindowJogFeedRateMmMin);
  const setMoveFeedRate = useUiStore((s) => s.setMoveWindowJogFeedRateMmMin);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const stepSizes = displayUnit === 'inches' ? STEP_SIZES_IN : STEP_SIZES;

  const profileList = Array.isArray(profiles) ? profiles : [];
  const activeProfile =
    profileList.find((profile) => profile.id === activeProfileId) ?? profileList[0];
  const isRuidaProfile = activeProfile?.firmware_type.trim().toLowerCase() === 'ruida';
  // Ruida already reports from its home corner. Offer an alternate drawing
  // readout from the top left. Keep every motion and saved position in work units.
  const bedReadout = isRuidaProfile && activeProfile && controllerPosition && activeProfile.origin !== 'top_left'
    ? {
      x: activeProfile.origin === 'top_right' ? activeProfile.bed_width_mm - controllerPosition.x : controllerPosition.x,
      y: activeProfile.origin === 'bottom_left' ? activeProfile.bed_height_mm - controllerPosition.y : controllerPosition.y,
    }
    : null;
  const canSwitch = isRuidaProfile ? !!bedReadout : !!controllerPosition && !!workPosition;
  const alternate = canSwitch && alternateReadout;
  const controllerOrWork = alternate ? controllerPosition : workPosition;
  const readout = isRuidaProfile
    ? (alternate ? bedReadout : controllerPosition)
    : controllerOrWork;
  const controllerLabel = t('panels.move.controller_readout', 'Controller zero');
  const workLabel = t('panels.move.work_readout', 'Work zero');
  const bedLabel = t('panels.move.bed_readout', 'Bed top left');
  const readoutOptions = [
    { value: 'default', label: isRuidaProfile ? controllerLabel : workLabel },
    { value: 'alternate', label: isRuidaProfile ? bedLabel : controllerLabel },
  ];
  const supportsZ = !isRuidaProfile && activeProfile?.supports_z_moves === true;
  const supportsManualZJog = supportsZ && activeProfile?.rotary_enabled !== true;
  const ruidaTableAxis = activeProfile?.ruida_table_axis ?? 'disabled';
  const supportsRuidaTableJog = isRuidaProfile && ruidaTableAxis !== 'disabled';
  const auxiliaryJogAxis = supportsRuidaTableJog
    ? ruidaTableAxis.toUpperCase()
    : supportsManualZJog
      ? 'Z'
      : null;
  const fireEnabled = activeProfile?.enable_laser_fire_button === true;
  const connected = sessionState !== 'disconnected';
  const alarmLocked = sessionState === 'alarm' || machineStatus?.run_state === 'alarm';
  const driver = useMachineStore((s) => s.firstUseRuntime?.controller_driver);
  const idle = sessionState === 'ready' && machineStatus?.run_state === 'idle';
  const outputUnconfirmed = idle && !connectionPreview &&
    (driver?.trim() || activeProfile?.firmware_type.trim())?.toLowerCase() === 'grbl' &&
    machineStatus.spindle_enabled === true && !machineStatus.invalid_spindle_speed &&
    machineStatus.spindle_speed === 0;
  const readyIdle = idle && !outputUnconfirmed;
  // A held continuous jog makes the controller report Jog. That must not
  // count as "not idle" for jog controls, or the jog cancels itself.
  const jogControlsReady =
    !outputUnconfirmed && sessionState === 'ready' &&
    (machineStatus?.run_state === 'idle' || machineStatus?.run_state === 'jog');
  // Gate manual controls on the connected controller's reported capabilities
  // (null while unknown - gates fail closed). Driver-string checks are not a
  // substitute: multiple controllers share the same constraints.
  const supportsAbsolutePositioning = capabilities?.reports_absolute_position === true;
  const homeSupported = capabilities?.can_home === true;
  const jogSupported = capabilities?.can_jog === true;
  const continuousJogSupported = capabilities?.can_jog_continuous === true;
  const unlockSupported = capabilities?.can_unlock === true;
  const manualFireSupported = capabilities?.can_manual_fire === true;
  const machineZeroReady = supportsAbsolutePositioning && readyIdle && machineCoordinatesValid;
  const machineZeroNeedsHome = supportsAbsolutePositioning && readyIdle && !machineCoordinatesValid;
  const showHomingNote = connected && supportsAbsolutePositioning && homeSupported
    && !machineCoordinatesValid && machineStatus?.run_state !== 'home' && !activeProfile?.rotary_enabled;
  const jogging = machineStatus?.run_state === 'jog';
  const hasSelection = !!project && selectedObjectIds.length > 0;
  const hasProject = !!project;
  const activeJob = isJobActive(jobProgress?.state);
  const jobPurpose = useMachineStore((s) => s.activeJobPurpose);
  const canChangeOrigin = supportsAbsolutePositioning && readyIdle && !activeJob && !jobPurpose;
  const tone = useMachineTone();
  const runState = machineStatus?.run_state;
  const stateWord = !connected
    ? t('panels.move.status_disconnected')
    : runState
      ? t(`panels.machine.status.run_state.${runState}`)
      : t(`status.connection.${sessionState}`);
  // A soft limit rejects the move before it starts and preserves position.
  const softLimit = runState === 'alarm' && machineStatus?.run_substate === 2;
  const alarmHint = !softLimit && homeSupported && activeProfile?.rotary_enabled !== true
    ? t('panels.move.banner_alarm_hint')
    : t('panels.move.banner_alarm_hint_no_home');
  // GRBL waits for Home in its startup alarm. Recovery/error sessions and
  // an in-progress homing cycle must still keep the button disabled.
  const homingAllowed = homeSupported
    && !activeJob
    && activeProfile?.rotary_enabled !== true
    && (readyIdle || (sessionState === 'alarm' && machineStatus?.run_state === 'alarm'));

  const hasFocusPin = focusCapabilities(activeProfile).method === 'focus_pin';
  const [focusing, setFocusing] = useState(false);
  const runAutofocus = async () => {
    setFocusing(true);
    try {
      await probeAutofocus();
    } finally {
      setFocusing(false);
    }
  };

  const [goX, setGoX] = useState(0);
  const [goY, setGoY] = useState(0);
  const [goZ, setGoZ] = useState(0);
  const [savedPositions, setSavedPositions] = useState<SavedPosition[]>([]);
  const [saveModalOpen, setSaveModalOpen] = useState(false);
  const [manageOpen, setManageOpen] = useState(false);
  const [positionName, setPositionName] = useState('');
  const [savedOpenChoice, setSavedOpenChoice] = useState<boolean | null>(storedSavedPositionsOpen);
  const savedPositionList = Array.isArray(savedPositions) ? savedPositions : [];
  const hiddenSavedPositionCount = Math.max(0, savedPositionList.length - 4);
  // Open by default when something is saved; the owner's own choice wins.
  const savedOpen = savedOpenChoice ?? savedPositionList.length > 0;
  const setSavedOpen = (open: boolean) => {
    setSavedOpenChoice(open);
    try {
      localStorage.setItem(SAVED_POSITIONS_OPEN_KEY, open ? '1' : '0');
    } catch {
      // The choice is simply not remembered.
    }
  };
  const [fireHeld, setFireHeld] = useState(false);
  const [finiteJogPending, setFiniteJogPending] = useState(false);

  // Continuous mode is an explicit, single-press choice. Never store it as a
  // distance: keyboard shortcuts and auxiliary axes always use finite steps.
  const [continuousSelected, setContinuousSelected] = useState(false);
  const jogPressRef = useRef<JogPress | null>(null);
  const finiteJogPendingRef = useRef(false);
  const goPositionInitializedRef = useRef(false);
  const fireTokenRef = useRef<string | null>(null);
  const fireStartPendingRef = useRef(false);
  const fireReleasePendingRef = useRef(false);
  const fireKeepaliveRef = useRef<number | null>(null);

  const notifyError = useCallback(
    (error: unknown, feedbackContext?: Partial<FeedbackSourceContext>) => {
      useNotificationStore.getState().push(wrapBackendError(backendErrorMessage(error)), 'error', {
        feedbackContext: {
          ...feedbackContext,
          ...backendErrorReportContext(error),
        },
      });
    },
    [],
  );

  const recheckFiniteJog = useCallback(async () => {
    const deadline = Date.now() + 2_000;
    let consecutiveIdle = 0;
    do {
      await new Promise((resolve) => window.setTimeout(resolve, 50));
      await refreshStatus();
      const runState = useMachineStore.getState().machineStatus?.run_state;
      if (runState === 'idle') {
        consecutiveIdle += 1;
        if (consecutiveIdle >= 2) return;
      } else if (runState === 'jog') {
        consecutiveIdle = 0;
      } else {
        return;
      }
    } while (Date.now() < deadline);
  }, [refreshStatus]);

  const runFiniteJog = useCallback(
    async (vector: JogVector) => {
      if (finiteJogPendingRef.current) return;
      finiteJogPendingRef.current = true;
      setFiniteJogPending(true);
      const xMm = vector.x * jogDistance;
      const yMm = vector.y * jogDistance;
      const zMm = vector.z ? vector.z * jogDistance : null;
      const feedRate = zMm === null
        ? moveFeedRate
        : activeProfile?.z_move_feed_mm_min ?? 300;
      try {
        await machineService.jog(xMm, yMm, feedRate, zMm);
        await recheckFiniteJog();
      } catch (error) {
        notifyError(error, {
          action: 'jog',
          feature: 'jog',
          jog_request: {
            x_mm: xMm,
            y_mm: yMm,
            z_mm: zMm,
            feed_rate_mm_min: feedRate,
            continuous: false,
          },
        });
      } finally {
        finiteJogPendingRef.current = false;
        setFiniteJogPending(false);
      }
    },
    [activeProfile?.z_move_feed_mm_min, jogDistance, moveFeedRate, notifyError, recheckFiniteJog],
  );

  const reloadSavedPositions = useCallback(async () => {
    try {
      const positions = await machineService.getSavedPositions();
      setSavedPositions(Array.isArray(positions) ? positions : []);
    } catch {
      setSavedPositions([]);
    }
  }, []);

  useEffect(() => {
    void reloadSavedPositions();
    void loadProfiles();
  }, [loadProfiles, reloadSavedPositions]);

  useEffect(() => {
    if (!connected || !workPosition || goPositionInitializedRef.current) return;
    goPositionInitializedRef.current = true;
    setGoX(workPosition.x);
    setGoY(workPosition.y);
    setGoZ(workPosition.z ?? 0);
  }, [connected, workPosition]);

  useEffect(() => {
    if (sessionState === 'disconnected') {
      goPositionInitializedRef.current = false;
    }
  }, [sessionState]);

  const stopFire = useCallback(async () => {
    const token = fireTokenRef.current;
    setFireHeld(false);
    if (fireKeepaliveRef.current !== null) {
      window.clearInterval(fireKeepaliveRef.current);
      fireKeepaliveRef.current = null;
    }
    fireTokenRef.current = null;
    if (!token) {
      if (fireStartPendingRef.current && !fireReleasePendingRef.current) {
        fireReleasePendingRef.current = true;
        await machineService.laserFireStop(null).catch(notifyError);
      }
      return;
    }
    fireReleasePendingRef.current = false;
    try {
      await machineService.laserFireStop(token);
    } catch (error) {
      notifyError(error);
    }
  }, [notifyError]);

  const cancelMotion = useCallback(async () => {
    try {
      await machineService.jogCancel();
      await refreshStatus();
      await refreshSessionState();
    } catch (error) {
      notifyError(error);
    }
  }, [notifyError, refreshSessionState, refreshStatus]);

  const releaseJog = useCallback((
    mode: 'complete' | 'cancel' | 'stop' = 'cancel',
    pointerId?: number,
  ) => {
    const press = jogPressRef.current;
    if (pointerId !== undefined && press?.pointerId !== pointerId) return;
    jogPressRef.current = null;
    if (press || mode !== 'complete') setContinuousSelected(false);
    if (press && press.kind !== 'step') window.clearTimeout(press.timer);
    if (press?.kind === 'continuous' || mode === 'stop') {
      void cancelMotion();
    } else if (press?.kind === 'step' && mode === 'complete' && readyIdle && jogSupported) {
      void runFiniteJog(press.vector);
    }
  }, [cancelMotion, jogSupported, readyIdle, runFiniteJog]);

  // Latest callbacks for the window listeners below. The listeners are set
  // up once: re-running that effect when a callback changes (machine status
  // updates change them) would run its cleanup, which releases the jog and
  // cancelled every held jog at its first Jog status report.
  const releaseJogRef = useRef(releaseJog);
  const stopFireRef = useRef(stopFire);
  releaseJogRef.current = releaseJog;
  stopFireRef.current = stopFire;

  useEffect(() => {
    const releaseAll = (event: globalThis.PointerEvent) => {
      releaseJogRef.current('complete', event.pointerId);
      void stopFireRef.current();
    };
    const cancelAll = () => {
      releaseJogRef.current('cancel');
      void stopFireRef.current();
    };
    const handleVisibility = () => {
      if (document.hidden) cancelAll();
    };
    window.addEventListener('blur', cancelAll);
    window.addEventListener('pointerup', releaseAll);
    window.addEventListener('pointercancel', cancelAll);
    document.addEventListener('visibilitychange', handleVisibility);
    return () => {
      window.removeEventListener('blur', cancelAll);
      window.removeEventListener('pointerup', releaseAll);
      window.removeEventListener('pointercancel', cancelAll);
      document.removeEventListener('visibilitychange', handleVisibility);
      // Unmount only: the panel closed while a jog or fire may be held.
      cancelAll();
    };
  }, []);

  useEffect(() => {
    const press = jogPressRef.current;
    if (!jogSupported || !jogControlsReady ||
        (press?.kind !== 'continuous' && !readyIdle) ||
        (!continuousJogSupported && press?.kind !== 'step')) {
      releaseJog();
    }
  }, [continuousJogSupported, jogControlsReady, jogSupported, readyIdle, releaseJog]);

  useEffect(() => {
    if (!readyIdle || !connected) {
      void stopFire();
    }
  }, [connected, readyIdle, stopFire]);

  const startJogPointer = (event: PointerEvent<HTMLButtonElement>, vector: JogVector) => {
    if (!jogSupported || !readyIdle || finiteJogPendingRef.current || jogPressRef.current) return;
    if (event.button > 0 || event.isPrimary === false) return;
    const { pointerId } = event;
    event.currentTarget.setPointerCapture?.(pointerId);
    if (!continuousSelected) {
      jogPressRef.current = { kind: 'step', pointerId, vector };
      return;
    }
    if (!continuousJogSupported) return;
    const press: JogPress = { kind: 'continuous', pointerId };
    const xMm = vector.x * HELD_STEP_MM;
    const yMm = vector.y * HELD_STEP_MM;
    // Poll one step at a time. Only the backend can advance the token after
    // an acknowledgement followed by an idle report with a changed position.
    const advance = async (previousStep?: string) => {
      if (jogPressRef.current !== press) return;
      const machine = useMachineStore.getState();
      const state = machine.machineStatus?.run_state;
      if (
        machine.sessionState !== 'ready' ||
        (state !== 'idle' && !(previousStep && state === 'jog')) ||
        !machine.capabilities?.can_jog ||
        !machine.capabilities.can_jog_continuous ||
        machine.activeProfileId !== activeProfileId ||
        document.hidden
      ) {
        releaseJog();
        return;
      }
      try {
        const token = await machineService.jog(xMm, yMm, moveFeedRate, null, true, previousStep);
        if (jogPressRef.current !== press) return;
        if (!token) {
          releaseJog();
          return;
        }
        press.timer = window.setTimeout(() => void advance(token), HELD_POLL_MS);
      } catch (error) {
        if (jogPressRef.current !== press) return;
        releaseJog();
        notifyError(error, {
          action: 'jog',
          feature: 'jog',
          jog_request: {
            x_mm: xMm, y_mm: yMm, z_mm: null,
            feed_rate_mm_min: moveFeedRate,
            continuous: true,
          },
        });
      }
    };
    const timer = window.setTimeout(() => {
      jogPressRef.current = press;
      void advance();
    }, HOLD_DELAY_MS);
    jogPressRef.current = { kind: 'waiting', pointerId, timer };
  };

  const handleGo = async () => {
    try {
      await machineService.moveLaserTo(goX, goY, moveFeedRate, supportsZ ? goZ : null);
      await refreshStatus();
      useNotificationStore.getState().push(
        t('panels.move.notifications.moving_to_coordinates', {
          x: roundDisplayLength(mmToDisplay(goX, displayUnit), displayUnit),
          y: roundDisplayLength(mmToDisplay(goY, displayUnit), displayUnit),
          unit: lengthUnitLabel(displayUnit),
        }),
        'info',
      );
    } catch (error) {
      notifyError(error);
    }
  };

  const handleGoMachineZero = async () => {
    if (!machineCoordinatesValid) {
      useNotificationStore.getState().push(t('errors.machine_zero_requires_home'), 'warning');
      return;
    }
    try {
      await machineService.returnToHomedXY(moveFeedRate);
      await refreshStatus();
      useNotificationStore
        .getState()
        .push(t('panels.move.notifications.moving_to_machine_zero'), 'info');
    } catch (error) {
      notifyError(error);
    }
  };

  const handleMoveLaserToSelection = async () => {
    try {
      await moveLaserToSelection('center');
      await refreshStatus();
    } catch (error) {
      notifyError(error);
    }
  };

  const handleSaveCurrent = async () => {
    const pos = workPosition;
    if (!pos) return;
    const name =
      positionName.trim() ||
      t('panels.move.default_position_name', { index: savedPositionList.length + 1 });
    try {
      const updated = await machineService.savePosition(
        name,
        pos.x,
        pos.y,
        supportsZ ? pos.z : null,
      );
      setSavedPositions(Array.isArray(updated) ? updated : []);
      setSaveModalOpen(false);
      setPositionName('');
    } catch (error) {
      notifyError(error);
    }
  };

  const handleDeleteSaved = async (id: string) => {
    try {
      const updated = await machineService.deleteSavedPosition(id);
      setSavedPositions(Array.isArray(updated) ? updated : []);
    } catch (error) {
      notifyError(error);
    }
  };

  const handleGoSaved = async (position: SavedPosition) => {
    try {
      await machineService.moveLaserTo(
        position.x,
        position.y,
        moveFeedRate,
        supportsZ ? (position.z ?? null) : null,
      );
      await refreshStatus();
      useNotificationStore
        .getState()
        .push(t('panels.move.notifications.moving_to_position', { name: position.name }), 'info');
    } catch (error) {
      notifyError(error);
    }
  };

  const handleGoOrigin = async () => {
    const origin = project?.user_origin;
    if (!origin) return;
    try {
      await machineService.moveLaserTo(origin[0], origin[1], moveFeedRate);
      await refreshStatus();
      useNotificationStore
        .getState()
        .push(t('panels.move.notifications.moving_to_user_origin'), 'info');
    } catch (error) {
      notifyError(error);
    }
  };

  const handleSetFinish = async () => {
    const pos = workPosition;
    if (!pos || !project) return;
    try {
      await setOptimization({ finish_position: 'custom_xy', finish_x: pos.x, finish_y: pos.y });
      useNotificationStore
        .getState()
        .push(t('panels.move.notifications.finish_position_set'), 'success');
    } catch (error) {
      notifyError(error);
    }
  };

  const handleFireStart = async (event: PointerEvent<HTMLButtonElement>) => {
    if (!fireEnabled || !readyIdle || fireTokenRef.current || fireStartPendingRef.current) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    fireStartPendingRef.current = true;
    fireReleasePendingRef.current = false;
    setFireHeld(true);
    try {
      const result = await machineService.laserFireStart(
        activeProfile?.default_fire_power_percent ?? 1,
      );
      fireStartPendingRef.current = false;
      if (fireReleasePendingRef.current) {
        fireReleasePendingRef.current = false;
        setFireHeld(false);
        await machineService.laserFireStop(result.token);
        return;
      }
      fireTokenRef.current = result.token;
      fireKeepaliveRef.current = window.setInterval(
        () => {
          const token = fireTokenRef.current;
          if (!token) return;
          void machineService.laserFireKeepalive(token).catch((error) => {
            void stopFire();
            notifyError(error);
          });
        },
        Math.max(100, result.keepalive_interval_ms),
      );
    } catch (error) {
      fireStartPendingRef.current = false;
      setFireHeld(false);
      notifyError(error);
    }
  };

  const completeJogPress = (_: JogDirection, event: PointerEvent<HTMLButtonElement>) =>
    releaseJog('complete', event.pointerId);
  const jogLabels: Record<JogDirection, string> = {
    northwest: t('panels.machine.jog.northwest'),
    up: t('panels.machine.jog.up'),
    northeast: t('panels.machine.jog.northeast'),
    left: t('panels.machine.jog.left'),
    right: t('panels.machine.jog.right'),
    southwest: t('panels.machine.jog.southwest'),
    down: t('panels.machine.jog.down'),
    southeast: t('panels.machine.jog.southeast'),
  };
  const selectedStep = roundDisplayLength(mmToDisplay(jogDistance, displayUnit), displayUnit);
  const stepOptions = [
    ...stepSizes.map((size) => ({ value: String(size), label: String(size) })),
    ...(continuousJogSupported ? [{
      value: 'continuous', label: '∞', ariaLabel: t('panels.move.continuous_jog'), hint: t('panels.move.hold_to_jog'),
    }] : []),
  ];
  const selectStep = (size: string) => {
    if (jogPressRef.current) releaseJog();
    setContinuousSelected(size === 'continuous');
    if (size !== 'continuous') setJogDistance(displayToMm(Number(size), displayUnit));
  };
  const feedField = (
    <div
      data-bottom-section="feed"
      className={wide ? undefined : '[&>label]:flex-col [&>label]:items-stretch [&>label]:gap-1 [&>label]:text-label [&>label>div]:w-full'}
    >
      <NumberInput
        label={labelWithUnit(
          t('panels.move.feed_mm_min'),
          speedUnitLabel(displayUnit, speedTimeUnit),
        )}
        value={speedInputValue(moveFeedRate, displayUnit, speedTimeUnit)}
        onChange={(v) => setMoveFeedRate(displaySpeedToMmMin(v, displayUnit, speedTimeUnit))}
        min={speedInputValue(1, displayUnit, speedTimeUnit)}
        max={speedInputValue(10000, displayUnit, speedTimeUnit)}
        step={speedStepForUnit(displayUnit, speedTimeUnit)}
        inputWidthClassName={wide ? undefined : 'w-full'}
      />
    </div>
  );

  const goDisabled = !supportsAbsolutePositioning || !readyIdle;
  const origin = project?.user_origin;
  const originText = origin && origin
    .map((mm) => roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit))
    .join(', ');

  return (
    <div
      className={
        wide
          ? 'bb-bottom-move text-label text-bb-text'
          : 'flex min-h-full flex-col pb-3 text-label text-bb-text'
      }
    >
      <Section
        bottomSection="position"
      >
        {!connected && (
          <MachineStateBanner
            tone="neutral"
            icon={<Cable size={16} />}
            title={t('panels.move.banner_disconnected_title')}
            testId="move-banner-disconnected"
          >
            {t('panels.move.banner_disconnected_hint')}
          </MachineStateBanner>
        )}
        {outputUnconfirmed && !activeJob && !jobPurpose && (
          <MachineStateBanner
            tone="paused"
            icon={<TriangleAlert size={16} />}
            title={t('errors.controller_output_unconfirmed')}
            testId="move-output-unconfirmed"
          >
            <RequestOutputOffButton />
          </MachineStateBanner>
        )}
        {connected && tone !== 'alarm' && <ControllerInputs status={machineStatus} />}
        {tone === 'alarm' && (
          <MachineStateBanner
            tone="alarm"
            icon={<TriangleAlert size={16} />}
            title={t('panels.move.banner_alarm_title')}
            testId="move-banner-alarm"
          >
            <ControllerInputs status={machineStatus} />
            {!machineStatus?.pin_states && <span className="block">{alarmHint}</span>}
          </MachineStateBanner>
        )}
        <div className="flex items-center gap-2">
          <span
            className="inline-flex min-w-0 flex-1 items-center gap-2 text-title text-bb-text"
            data-testid="move-machine-state"
          >
            <span
              aria-hidden="true"
              className={`h-2 w-2 shrink-0 rounded-full ${STATE_TONE_DOT_CLASS[tone]}`}
              data-testid="move-machine-state-dot"
            />
            <span className="truncate">{stateWord}</span>
          </span>
          <span className="-mr-[5px]">
            <ToolButton
              tone="quiet"
              label={t('panels.move.get_position')}
              icon={<RefreshCw size={16} aria-hidden />}
              onClick={() => void refreshStatus()}
              disabled={!connected || !supportsAbsolutePositioning}
            />
          </span>
        </div>
        {canSwitch && (
          <SegmentedControl
            label={t('panels.move.readout', 'Display only')}
            options={readoutOptions}
            value={alternate ? 'alternate' : 'default'}
            onChange={(value) => setAlternateReadout(value === 'alternate')}
          />
        )}
        <div
          role="group"
          aria-label={t('panels.move.current_position', {
            position: positionText(readout, supportsZ, displayUnit),
          })}
        >
          <Readout
            items={[
              { label: 'X', value: axisReadout(readout?.x, displayUnit) },
              { label: 'Y', value: axisReadout(readout?.y, displayUnit) },
              ...(supportsZ ? [{ label: 'Z', value: axisReadout(controllerOrWork?.z, displayUnit) }] : []),
            ]}
          />
        </div>
        {showHomingNote && (
          <p className="m-0 text-hint text-bb-text-muted" role="status">
            {t('panels.move.position_not_homed')}
          </p>
        )}
        {wide && connected && <StatusDisplay />}
        <div className="flex flex-wrap gap-1.5">
          <Button
            fill
            icon={<MachineHome size={16} />}
            onClick={() => void home()}
            disabled={!homingAllowed}
          >
            {t('panels.machine.jog.home')}
          </Button>
          <Button
            fill
            tone={alarmLocked ? 'danger' : 'default'}
            icon={<Unlock size={14} />}
            onClick={() => void unlock()}
            disabled={!unlockSupported || !alarmLocked}
          >
            {t('panels.machine.jog.unlock')}
          </Button>
        </div>
        {hasFocusPin && (
          <div className="flex flex-col gap-1">
            <Button
              fill
              icon={<Focus size={14} />}
              onClick={() => void runAutofocus()}
              disabled={!readyIdle || activeJob}
              busy={focusing}
            >
              {t('panels.machine.camera.autofocus')}
            </Button>
            <p className="m-0 text-hint text-bb-text-muted">{t('panels.move.autofocus_hint')}</p>
          </div>
        )}
      </Section>

      {/* Wide layout: the feed field keeps its own bottom-bar group. */}
      {wide && feedField}

      <Section
        title={t('panels.move.jog')}
        bottomSection="jog"
        hint={continuousSelected && continuousJogSupported ? t('panels.move.hold_arrow') : undefined}
        className={wide ? undefined : 'shadow-[inset_0_1px_0_rgb(var(--bb-border))]'}
      >
        <div className="flex flex-wrap items-center justify-center gap-3.5">
          <JogDial
            disabled={!jogSupported || !jogControlsReady || finiteJogPending}
            labels={jogLabels}
            onPressStart={(dir, event) => startJogPointer(event, JOG_VECTORS[dir])}
            onPressEnd={completeJogPress}
            onPressCancel={() => releaseJog()}
          />
          <div className="flex flex-1 flex-col gap-2.5">
            <div className="flex flex-col gap-1">
              <span className="text-label text-bb-text-muted">
                {labelWithUnit(t('panels.machine.jog.step_size_mm'), lengthUnitLabel(displayUnit))}
              </span>
              <SegmentedControl
                label={labelWithUnit(t('panels.machine.jog.step_size_mm'), lengthUnitLabel(displayUnit))}
                value={continuousSelected ? 'continuous' : String(selectedStep)}
                options={stepOptions}
                onChange={selectStep}
              />
            </div>
            {!wide && feedField}
          </div>
        </div>
        {auxiliaryJogAxis && (
          <div className="flex flex-col gap-1">
            <span className="text-label text-bb-text-muted">
              {supportsRuidaTableJog
                ? t('panels.move.lift_table_axis', { axis: auxiliaryJogAxis })
                : t('panels.move.axis_z')}
            </span>
            <div className="flex flex-wrap gap-1.5">
              <Button
                fill
                icon={<ArrowDown size={14} />}
                disabled={!jogSupported || !readyIdle || finiteJogPending || continuousSelected}
                onClick={() => void runFiniteJog({ x: 0, y: 0, z: -1 })}
                data-testid="auxiliary-axis-jog-negative"
              >
                {auxiliaryJogAxis}−
              </Button>
              <Button
                fill
                icon={<ArrowUp size={14} />}
                disabled={!jogSupported || !readyIdle || finiteJogPending || continuousSelected}
                onClick={() => void runFiniteJog({ x: 0, y: 0, z: 1 })}
                data-testid="auxiliary-axis-jog-positive"
              >
                {auxiliaryJogAxis}+
              </Button>
            </div>
          </div>
        )}
        {jogging && continuousJogSupported && (
          <button data-testid="stop-jog-button"
            type="button"
            className="inline-flex h-bb-control w-full items-center justify-center gap-1.5 rounded-bb-control bg-bb-error px-2.5 text-label font-semibold text-bb-on-error hover:bg-bb-error-hover"
            onClick={() => releaseJog('stop')}
          >
            <Square size={14} />
            {t('panels.move.stop_jog')}
          </button>
        )}
      </Section>

      <Section
        title={t('panels.move.go_to_position')}
        bottomSection="goto"
        actions={
          <Button
            tone="quiet"
            wrap
            // Sits in the heading row without making it taller, its text at the panel's edge.
            className="-my-[5px] -mr-2.5 ml-auto"
            disabled={!workPosition}
            onClick={() => {
              const pos = workPosition;
              if (!pos) return;
              setGoX(pos.x);
              setGoY(pos.y);
              setGoZ(pos.z ?? 0);
            }}
          >
            {t('panels.move.use_current')}
          </Button>
        }
      >
        <div className="flex flex-wrap gap-1.5">
          <AxisField axis={t('panels.move.axis_x')} value={goX} onChange={setGoX} unit={displayUnit} step={[1, 0.05]} />
          <AxisField axis={t('panels.move.axis_y')} value={goY} onChange={setGoY} unit={displayUnit} step={[1, 0.05]} />
          {supportsZ && (
            <AxisField axis={t('panels.move.axis_z')} value={goZ} onChange={setGoZ} unit={displayUnit} step={[0.1, 0.005]} />
          )}
          <Button
            tone="tint"
            className="ml-auto"
            disabled={goDisabled}
            onClick={() => void handleGo()}
            data-testid="goto-button"
          >
            {t('common.go')}
          </Button>
        </div>
        <div className={BUTTON_PAIRS}>
          <Tooltip label={t('panels.move.return_homed_xy_help')}>
            <Button
              wrap
              icon={<MapPin size={16} aria-hidden />}
              aria-label={t('panels.move.go_machine_zero')}
              disabled={!machineZeroReady}
              onClick={() => void handleGoMachineZero()}
              data-testid="goto-machine-zero-button"
              // A disabled button gets no hover or focus, so the help falls back to the native title.
              title={machineZeroReady ? undefined : t('panels.move.return_homed_xy_help')}
            >
              {t('panels.move.homed_xy')}
            </Button>
          </Tooltip>
          <Button
            wrap
            icon={<Group size={16} aria-hidden />}
            aria-label={t('panels.move.laser_to_selection')}
            disabled={!supportsAbsolutePositioning || !readyIdle || !hasSelection}
            onClick={() => void handleMoveLaserToSelection()}
          >
            {t('panels.move.selection')}
          </Button>
        </div>
        {machineZeroNeedsHome && !showHomingNote && (
          <p className="m-0 text-hint text-bb-text-muted">{t('errors.machine_zero_requires_home')}</p>
        )}
      </Section>

      <Section
        title={t('panels.move.origin_finish')}
        bottomSection="origin"
        hint={originText && `${t('panels.move.origin')} ${originText}`}
      >
        <div className={BUTTON_PAIRS}>
          <Button wrap icon={<Crosshair size={16} aria-hidden />}
            disabled={!canChangeOrigin || !hasProject} onClick={() => void setWorkOrigin()}>
            {t('panels.move.set_user_origin')}
          </Button>
          <Button wrap icon={<RotateCcw size={16} aria-hidden />}
            disabled={!canChangeOrigin || !origin} onClick={() => void resetWorkOrigin()}>
            {t('panels.move.clear_user_origin')}
          </Button>
          <Button wrap icon={<Flag size={16} aria-hidden />}
            disabled={!canChangeOrigin || !workPosition || !hasProject} onClick={() => void handleSetFinish()}>
            {t('panels.move.set_finish_position')}
          </Button>
          <Button wrap icon={<Navigation size={16} aria-hidden />}
            disabled={!canChangeOrigin || !origin} onClick={() => void handleGoOrigin()}>
            {t('panels.move.go_to_user_origin')}
          </Button>
        </div>
        {!hasProject && (
          <p className="m-0 text-hint text-bb-text-muted">{t('panels.move.project_actions_disabled')}</p>
        )}
      </Section>

      <Section bottomSection="saved">
        <div className="-mr-[5px] flex flex-wrap items-center gap-x-1 gap-y-0.5">
          <button onClick={() => setSavedOpen(!savedOpen)}
            type="button"
            aria-expanded={savedOpen}
            className="-ml-1 inline-flex min-h-[22px] items-center gap-1.5 whitespace-nowrap rounded-bb-control px-1 text-label font-medium text-bb-text-soft hover:text-bb-text"
          >
            <ChevronRight
              size={12}
              className={`shrink-0 text-bb-text-muted transition-transform motion-reduce:transition-none ${savedOpen ? 'rotate-90' : ''}`}
            />
            {t('panels.move.saved_positions')} ({savedPositionList.length})
          </button>
          <span className="flex-1" />
          <ToolButton
            tone="quiet"
            label={t('panels.move.save_current')}
            icon={<Save size={16} aria-hidden />}
            disabled={!supportsAbsolutePositioning || !workPosition}
            onClick={() => {
              setSaveModalOpen(true);
              setSavedOpen(true);
            }}
          />
          {savedPositionList.length > 0 && <ToolButton
            tone="quiet"
            label={t('panels.move.manage')}
            hint={t('panels.move.manage_positions')}
            icon={<Settings size={16} aria-hidden />}
            onClick={() => {
              setManageOpen(true);
              setSavedOpen(true);
            }}
          />}
        </div>
        {savedOpen && (
          <>
            {saveModalOpen && (
              <div className="flex flex-col gap-2 rounded-[9px] bg-bb-track p-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-label font-medium text-bb-text">{t('panels.move.save_position')}</span>
                  <IconButton
                    size="xs"
                    icon={<X size={14} />}
                    label={t('common.close')}
                    onClick={() => setSaveModalOpen(false)}
                  />
                </div>
                <TextInput
                  labelHidden
                  label={t('panels.move.position_name')}
                  placeholder={t('panels.move.position_name')}
                  value={positionName}
                  onChange={setPositionName}
                  inputWidthClassName="w-full"
                />
                <div className="flex">
                  <Button tone="primary" onClick={() => void handleSaveCurrent()}>
                    {t('common.save')}
                  </Button>
                </div>
              </div>
            )}
            {manageOpen && (
              <div className="flex flex-col gap-1.5 rounded-[9px] bg-bb-track p-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-label font-medium text-bb-text">{t('panels.move.manage_positions')}</span>
                  <IconButton
                    size="xs"
                    icon={<X size={14} />}
                    label={t('common.close')}
                    onClick={() => setManageOpen(false)}
                  />
                </div>
                {savedPositionList.map((position) => (
                  <div key={position.id} className="flex items-center gap-1">
                    <span className="min-w-0 flex-1 truncate text-bb-text-muted">{position.name}</span>
                    <IconButton
                      size="xs"
                      icon={<Trash2 size={13} />}
                      label={t('panels.move.delete_position_title')}
                      onClick={() => void handleDeleteSaved(position.id)}
                    />
                  </div>
                ))}
              </div>
            )}
            {savedPositionList.length === 0 ? (
              <p className="m-0 text-hint text-bb-text-muted">{t('panels.move.no_saved_positions')}</p>
            ) : (
              <div className="flex flex-col gap-1.5">
                {savedPositionList.slice(0, 4).map((position) => (
                  <div key={position.id} className="flex items-center gap-1.5">
                    <MapPin size={13} className="shrink-0 text-bb-text-dim" />
                    <span className="min-w-0 flex-1 truncate text-bb-text-muted">
                      {t('panels.move.saved_position_summary', {
                        name: position.name,
                        x: roundDisplayLength(mmToDisplay(position.x, displayUnit), displayUnit),
                        y: roundDisplayLength(mmToDisplay(position.y, displayUnit), displayUnit),
                        z:
                          position.z == null
                            ? ''
                            : roundDisplayLength(mmToDisplay(position.z, displayUnit), displayUnit),
                      })}
                    </span>
                    <Button
                      tone="tint"
                      disabled={goDisabled}
                      onClick={() => void handleGoSaved(position)}
                      aria-label={`${t('common.go')} ${position.name}`}
                    >
                      {t('common.go')}
                    </Button>
                  </div>
                ))}
                {hiddenSavedPositionCount > 0 && (
                  <p className="m-0 pl-5 text-hint text-bb-text-dim">
                    {t('panels.move.saved_positions_more', { count: hiddenSavedPositionCount })}
                  </p>
                )}
              </div>
            )}
          </>
        )}
      </Section>

      {/* Tall layout: Hold to Fire sits at the bottom of the panel. */}
      {!wide && <div className="flex-1" />}

      {fireEnabled && manualFireSupported && (
        <Section bottomSection="safety">
          <div className="flex flex-wrap items-center gap-2">
            <Button
              fill
              tone="caution"
              icon={<Flame size={14} />}
              className={fireHeld ? FIRE_HELD : undefined}
              disabled={!readyIdle}
              onPointerDown={(event) => void handleFireStart(event)}
              onPointerUp={() => void stopFire()}
              onPointerCancel={() => void stopFire()}
              onLostPointerCapture={() => void stopFire()}
            >
              {t('panels.move.fire_hold')}
            </Button>
            <span className="text-hint text-bb-text-muted">
              {t('panels.move.fire_power', { power: activeProfile?.default_fire_power_percent ?? 1 })}
            </span>
          </div>
        </Section>
      )}

      {!wide && connected && <div className="px-3.5"><StatusDisplay /></div>}
      {SHOW_CONNECTION_PREVIEW && (
        <div className={wide ? 'space-y-0.5' : 'space-y-0.5 px-3.5 pt-2'}>
          <Toggle
            label={t('panels.move.preview_connected_ui')}
            checked={connectionPreview}
            onChange={setConnectionPreview}
          />
          <p className="m-0 text-hint text-bb-text-muted">{t('panels.move.preview_connected_help')}</p>
        </div>
      )}
    </div>
  );
}
