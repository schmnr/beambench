import { useAutoStartStore } from './autoStartStore';
import * as firstUse from '../services/firstUse';
import type { MachineRuntimeState } from '../types/machine';
import { create } from 'zustand';
import { useRemoteHostStore } from './remoteHostStore';
import type {
  DiscoveryScanState,
  SessionState,
  MachineStatus,
  PortInfo,
  JobProgress,
  PreflightReport,
  MachineProfile,
  FrameMode,
  ControllerConnectionResult,
  ControllerConnectionEndpoint,
  ControllerMismatchDecision,
  ControllerSelection,
  ControllerModel,
  MachineConnectionPreference,
  DeviceCapabilities,
  LihuiyuUsbDeviceInfo,
  JczUsbDeviceInfo,
  GalvoConnectionOptions,
  XToolV2MeasureResult,
} from '../types/machine';
import type { Project } from '../types/project';
import { machineService } from '../services/machineService';
import { discoveryService } from '../services/discoveryService';
import { appService } from '../services/appService';
import { useNotificationStore } from './notificationStore';
import { notifyMachineError } from '../services/usbAccess';
import { usePreviewStore } from './previewStore';
import { useCameraStore } from './cameraStore';
import { depthPassText } from '../utils/depthPass';
import { unlockJobAudio } from '../utils/jobSound';
import { useProjectStore } from './projectStore';
import { useUiStore } from './uiStore';
import { useAppStore } from './appStore';
import { sessionJobOptions } from '../types/jobOptions';
import {
  backendErrorMessage, backendErrorReportContext, localizeBackendMessage, wrapBackendError,
} from '../i18n/errors';
import { formatWorkspaceBoundsError } from '../i18n/previewBoundsError';
import { effectiveStartFrom, rotaryUsesCurrentPosition } from '../utils/startFrom';
import i18n from '../i18n';

/**
 * Bumped when the connection starts or ends. A status poll answered by an
 * earlier connection must not overwrite the current connection's state, such
 * as turning a disconnected machine back to Ready.
 */
let connectionGeneration = 0;
const beginConnectionChange = () => {
  connectionGeneration += 1;
};
const isCurrentConnection = (generation: number) => generation === connectionGeneration;

const notifyError = notifyMachineError;
const notifySuccess = (msg: string) => useNotificationStore.getState().push(msg, 'success');

function selectedBounds(project: Project | null | undefined, objectIds: string[] | undefined) {
  if (!project || !objectIds || objectIds.length === 0) return null;
  const selected = project.objects.filter((object) => objectIds.includes(object.id));
  if (selected.length === 0) return null;
  return selected.slice(1).reduce(
    (bounds, object) => ({
      min: {
        x: Math.min(bounds.min.x, object.bounds.min.x),
        y: Math.min(bounds.min.y, object.bounds.min.y),
      },
      max: {
        x: Math.max(bounds.max.x, object.bounds.max.x),
        y: Math.max(bounds.max.y, object.bounds.max.y),
      },
    }),
    selected[0].bounds,
  );
}

// The preview machine simulates a fully-featured GRBL controller.
const PREVIEW_CAPABILITIES: DeviceCapabilities = {
  can_home: true,
  can_jog: true,
  can_jog_continuous: true,
  can_unlock: true,
  can_pause_resume: true,
  can_set_origin: true,
  can_frame: true,
  can_run_job: true,
  reports_absolute_position: true,
  can_manual_fire: true,
  can_adjust_overrides: true,
  can_send_to_controller: false,
  has_controller_storage: false,
  supports_rotary: false,
  supports_cylinder: false,
  supports_camera_alignment: false,
};
const invalidateMachinePreview = () => usePreviewStore.getState().invalidate();
const suppressedProfileEvents = new Map<string, number>();
const PREVIEW_CONNECTED_PORT = 'Preview machine';
type ControllerConnectionChallenge = Extract<ControllerConnectionResult, { status: 'challenge' }>;

/**
 * Say which pass a sliced job stopped in: Start at pass needs it to continue
 * the job. The message stays until the user closes it.
 */
export function notifyDepthPassStopped(depthPass: NonNullable<JobProgress['depth_pass']>) {
  useNotificationStore.getState().push(
    depthPassText(i18n.t, depthPass, true),
    'info',
    { autoDismissMs: null, instruction: true },
  );
}

export function controllerEndpointDisplayName(endpoint: ControllerConnectionEndpoint): string {
  if (endpoint.type === 'serial') return endpoint.port_name;
  if (endpoint.type === 'usb') {
    return `${endpoint.device_id} (${endpoint.vendor_id.toString(16).padStart(4, '0')}:${endpoint.product_id.toString(16).padStart(4, '0')})`;
  }
  const host = endpoint.host.trim();
  const displayHost =
    host.includes(':') && !(host.startsWith('[') && host.endsWith(']')) ? `[${host}]` : host;
  return `${displayHost}:${endpoint.port}`;
}

function connectionPreferenceFromEndpoint(
  endpoint: ControllerConnectionEndpoint,
  controllerSelection: ControllerSelection,
): MachineConnectionPreference | null {
  if (endpoint.type === 'serial') {
    return {
      type: 'serial',
      port_name: endpoint.port_name,
      baud_rate: endpoint.baud_rate,
      controller_selection: controllerSelection,
    };
  }
  if (endpoint.type === 'tcp' || endpoint.type === 'udp') {
    return {
      type: 'network',
      host: endpoint.host.trim(),
      port: endpoint.port,
      controller_selection: controllerSelection,
    };
  }
  return null;
}

async function rememberSuccessfulConnection(
  endpoint: ControllerConnectionEndpoint,
  controllerSelection: ControllerSelection,
): Promise<void> {
  const preference = connectionPreferenceFromEndpoint(endpoint, controllerSelection);
  if (!preference) return;

  const state = useMachineStore.getState();
  const profile = state.profiles.find((candidate) => candidate.id === state.activeProfileId);
  if (!profile || JSON.stringify(profile.connection_preference) === JSON.stringify(preference)) {
    return;
  }

  suppressProfileEvent('profile.saved', profile.id);
  try {
    const saved = await machineService.saveMachineProfile({
      ...profile,
      connection_preference: preference,
    });
    useMachineStore.setState((current) => ({
      profiles: current.profiles.map((candidate) =>
        candidate.id === saved.id ? saved : candidate,
      ),
    }));
  } catch (error) {
    releaseSuppressedProfileEvent('profile.saved', profile.id);
    const message = `The machine connected, but its connection settings could not be saved: ${String(error)}`;
    useMachineStore.setState({ error: message });
    notifyError(message);
  }
}

function makePreviewMachineStatus(): MachineStatus {
  return {
    run_state: 'idle',
    machine_position: { x: 0, y: 0, z: 0 },
    work_position: { x: 0, y: 0, z: 0 },
    feed_rate: 0,
    spindle_speed: 0,
    feed_override: 100,
    spindle_override: 100,
    rapid_override: 100,
    pin_states: '',
  };
}

function isAlreadyConnectedError(error: unknown): boolean {
  return String(error).toLowerCase().includes('already connected');
}

/** The backend's code for "accept the first-use warning for this board first". */
export const GALVO_FIRST_USE_ACKNOWLEDGEMENT_REQUIRED =
  '[galvo_first_use_acknowledgement_required]';

function isGalvoFirstUseAcknowledgementRequired(error: unknown): boolean {
  return String(error).includes(GALVO_FIRST_USE_ACKNOWLEDGEMENT_REQUIRED);
}

function profileEventKey(eventType: string, profileId?: string | null) {
  return `${eventType}:${profileId ?? '__none__'}`;
}

export function suppressProfileEvent(eventType: string, profileId?: string | null) {
  const key = profileEventKey(eventType, profileId);
  suppressedProfileEvents.set(key, (suppressedProfileEvents.get(key) ?? 0) + 1);
}

export function releaseSuppressedProfileEvent(eventType: string, profileId?: string | null) {
  const key = profileEventKey(eventType, profileId);
  const current = suppressedProfileEvents.get(key) ?? 0;
  if (current <= 1) {
    suppressedProfileEvents.delete(key);
  } else {
    suppressedProfileEvents.set(key, current - 1);
  }
}

export function consumeSuppressedProfileEvent(
  eventType: string,
  profileId?: string | null,
): boolean {
  const key = profileEventKey(eventType, profileId);
  const current = suppressedProfileEvents.get(key) ?? 0;
  if (current <= 0) return false;
  releaseSuppressedProfileEvent(eventType, profileId);
  return true;
}

export function resetSuppressedProfileEvents() {
  suppressedProfileEvents.clear();
}

/**
 * The objects a frame goes around: the selection while Selection only is on,
 * and null for the whole job. An empty selection is sent as it is, so the
 * laser refuses it instead of framing everything.
 */
export function frameSelection(): string[] | null {
  return useMachineStore.getState().frameSelectedOnly
    ? [...useProjectStore.getState().selectedObjectIds]
    : null;
}

/**
 * The connected controller is a JCZ galvo board: chosen by name, or found
 * again when the app took up a connection it already had.
 */
export function isJczSession(state: Pick<MachineStoreState, 'runtimeControllerModel' | 'controllerSelection'>) {
  return state.runtimeControllerModel === 'jcz_lmc' ||
    (state.controllerSelection.mode === 'known_driver' && state.controllerSelection.driver === 'jcz_galvo');
}

/** What a running frame goes around, as the laser panel last asked for it. */
export interface FramedInputs {
  /** The frame these belong to, once it runs. No other frame is ever asked to follow them. */
  frameId: string | null;
  /** The project the frame was started on. It never changes while the frame runs. */
  projectId: string | null;
  project: Project | null;
  mode: FrameMode;
  /** The objects framed, or null for the whole job. */
  selection: string[] | null;
  speed: number;
}

interface MachineStoreState {
  // Connection
  sessionState: SessionState;
  machineStatus: MachineStatus | null;
  machineCoordinatesValid: boolean;
  availablePorts: PortInfo[];
  availableLihuiyuUsbDevices: LihuiyuUsbDeviceInfo[];
  availableJczUsbDevices: JczUsbDeviceInfo[];
  /** A galvo connection waiting for the user to accept the first-use warning. */
  galvoFirstUsePrompt: { device: JczUsbDeviceInfo; options: GalvoConnectionOptions } | null;
  connectedPort: string | null;
  connectionPreview: boolean;
  controllerSelection: ControllerSelection;
  controllerConnectionChallenge: ControllerConnectionChallenge | null;
  /** Capabilities of the connected controller; null while unknown (UI gates fail closed). */
  capabilities: DeviceCapabilities | null;
  controllerSettings: Record<string, string> | null;
  runtimeControllerModel: ControllerModel | null;
  firstUseRuntime?: MachineRuntimeState;

  // Job
  jobProgress: JobProgress | null;
  activeJobPurpose: 'job' | 'frame' | null;
  /** Why the last job or frame stopped early; kept until dismissed or the next one starts. */
  lastJobFailure: string | null;
  dismissJobFailure: () => void;
  emergencyStopGeneration: number;
  /** Manual lift distance belongs to the connection, even across panel remounts and Stop. */
  bslHeightRevision: number;
  bslLiftStepMm: number;
  /** Monotonic counter bumped on job launches and terminal/disconnect events so delayed IPC replies cannot overwrite newer state. */
  jobLifecycleGeneration: number;
  preflightReport: PreflightReport | null;

  // Profiles
  profiles: MachineProfile[];
  activeProfileId: string | null;

  // Discovery
  discoveryState: DiscoveryScanState;

  // Job options
  frameSelectedOnly: boolean;
  /** The frame shape chosen in the laser panel. */
  frameMode: FrameMode;
  /** The frame the BSL driver is tracing for the laser panel, until it stops. */
  bslFrame: { id: string; projectId: string; pointer?: 'crosshair' | 'rotary' } | null;
  /** What the running frame was last asked to trace. */
  framed: FramedInputs | null;
  /** Why the running frame could not follow the last change to the artwork. */
  frameNotice: string | null;
  /** Why the BSL driver's last frame did not start or did not last. */
  bslFrameError: string | null;

  // UI state
  loading: boolean;
  error: string | null;
  showPreflightDialog: boolean;

  // Actions
  refreshPorts: () => Promise<void>;
  refreshLihuiyuUsbDevices: () => Promise<void>;
  refreshJczUsbDevices: () => Promise<void>;
  connectJczGalvo: (device: JczUsbDeviceInfo, options: GalvoConnectionOptions) => Promise<void>;
  acceptGalvoFirstUse: () => Promise<void>;
  dismissGalvoFirstUse: () => void;
  connect: (portName: string, baudRate?: number, selection?: ControllerSelection) => Promise<void>;
  connectNetwork: (host: string, port: number, selection?: ControllerSelection) => Promise<void>;
  pairXToolV2: (host: string, port: number) => Promise<void>;
  xtoolV2Measure: (xMm?: number, yMm?: number) => Promise<XToolV2MeasureResult | null>;
  captureXToolV2Camera: (cameraKind?: string) => Promise<void>;
  captureAliencellCamera: () => Promise<void>;
  /**
   * Connect a GRBL controller at exactly this port and speed with no
   * detection. The power scale is the active profile's maximum S value,
   * which the user has confirmed.
   */
  connectManually: (portName: string, baudRate: number, confirmedSValueMax: number) => Promise<void>;
  connectUsb: (device: LihuiyuUsbDeviceInfo) => Promise<void>;
  setControllerSelection: (selection: ControllerSelection) => void;
  continueControllerConnection: (decision?: ControllerMismatchDecision) => Promise<void>;
  disconnect: () => Promise<void>;
  loadRuntimeCapabilities: () => Promise<void>;
  setConnectionPreview: (enabled: boolean) => void;
  refreshStatus: () => Promise<void>;
  refreshSessionState: () => Promise<void>;
  hydrateSession: () => Promise<void>;
  home: () => Promise<void>;
  probeAutofocus: () => Promise<void>;
  unlock: () => Promise<void>;
  jog: (
    xMm: number,
    yMm: number,
    feedRate: number,
    zMm?: number | null,
    continuous?: boolean,
  ) => Promise<void>;
  runPreflight: () => Promise<PreflightReport | null>;
  startJob: (allowAdvisories?: boolean) => Promise<void>;
  frameJob: (
    frameMode?: FrameMode,
    selectedObjectIds?: string[],
    laserOnOverride?: boolean,
    useVisibleSource?: boolean,
  ) => Promise<JobProgress | null>;
  refreshJobProgress: () => Promise<void>;
  pauseJob: () => Promise<void>;
  resumeJob: () => Promise<void>;
  cancelJob: () => Promise<void>;
  finishFraming: (frameId: string) => Promise<void>;
  setFrameMode: (mode: FrameMode) => void;
  /** Trace the open project with the BSL driver until Stop. A failure is kept in `bslFrameError`. */
  startBslFrame: (projectId: string) => Promise<void>;
  setFramed: (framed: FramedInputs | null) => void;
  setFrameNotice: (notice: string | null) => void;
  loadProfiles: () => Promise<void>;
  saveProfile: (profile: MachineProfile) => Promise<void>;
  deleteProfile: (profileId: string) => Promise<void>;
  setActiveProfile: (profileId: string | null) => Promise<void>;
  refreshDiscoveryState: () => Promise<void>;
  startDiscovery: () => Promise<void>;
  cancelDiscovery: () => Promise<void>;
  connectCandidate: (candidateId: string) => Promise<void>;
  /** Correlation ID for the latest failed discovery connect attempt (used to fetch its exact galvo setup record). */
  lastConnectRecordId: string | null;
  bootstrapProfileFromCandidate: (candidateId: string, profileName?: string) => Promise<void>;
  /** Show a machine galvo setup just saved and made active. */
  adoptBslMachine: (profile: MachineProfile) => Promise<void>;
  /** `sentMessage` replaces the routine notice, for a stop that ends framing. */
  emergencyStop: (sentMessage?: string) => Promise<void>;
  /** Show the physical stop advice, in place of any earlier one. */
  warnStopUnconfirmed: (message: string) => void;
  clearStopWarning: () => void;
  setWorkOrigin: () => Promise<void>;
  resetWorkOrigin: () => Promise<void>;
  setFrameSelectedOnly: (val: boolean) => void;
  openPreflightDialog: () => void;
  closePreflightDialog: () => void;
}

// The physical stop advice now on screen. The laser may still answer a later
// try of the same Emergency Stop, which replaces or removes it.
let stopWarningId: string | null = null;

export const useMachineStore = create<MachineStoreState>((set, get) => ({
  sessionState: 'disconnected',
  machineStatus: null,
  machineCoordinatesValid: false,
  availablePorts: [],
  availableLihuiyuUsbDevices: [],
  availableJczUsbDevices: [],
  galvoFirstUsePrompt: null,
  connectedPort: null,
  connectionPreview: false,
  controllerSelection: { mode: 'known_driver', driver: 'grbl' },
  controllerConnectionChallenge: null,
  capabilities: null,
  controllerSettings: null,
  runtimeControllerModel: null,
  jobProgress: null,
  activeJobPurpose: null,
  lastJobFailure: null,
  dismissJobFailure: () => set({ lastJobFailure: null }),
  emergencyStopGeneration: 0,
  bslHeightRevision: 0,
  bslLiftStepMm: 10,
  jobLifecycleGeneration: 0,
  preflightReport: null,
  profiles: [],
  activeProfileId: null,
  discoveryState: {
    phase: 'idle',
    status_text: 'Waiting for connection...',
    candidates: [],
    scanned_serial_count: 0,
    scanned_tcp_count: 0,
    scanned_usb_count: 0,
    started_at: null,
    completed_at: null,
  },
  frameSelectedOnly: false,
  frameMode: 'rectangular',
  bslFrame: null,
  lastConnectRecordId: null,
  framed: null,
  frameNotice: null,
  bslFrameError: null,
  loading: false,
  error: null,
  showPreflightDialog: false,

  refreshPorts: async () => {
    if (get().connectionPreview) {
      set({ availablePorts: [], error: null });
      return;
    }
    try {
      const ports = await machineService.listSerialPorts();
      set({ availablePorts: ports, error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  refreshLihuiyuUsbDevices: async () => {
    if (get().connectionPreview) {
      set({ availableLihuiyuUsbDevices: [], error: null });
      return;
    }
    try {
      const devices = await machineService.listLihuiyuUsbDevices();
      set({ availableLihuiyuUsbDevices: devices, error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  connect: async (portName, baudRate, selection) => {
    beginConnectionChange();
    set({ loading: true, error: null });
    try {
      if (get().connectionPreview) {
        set({ connectionPreview: false });
      }
      const controllerSelection = selection ?? get().controllerSelection;
      set({ controllerSelection });
      const result = await machineService.beginControllerConnection(
        portName,
        baudRate,
        controllerSelection,
      );
      if (result.status === 'challenge') {
        set({
          sessionState: 'disconnected',
          connectedPort: null,
          machineStatus: null,
          machineCoordinatesValid: false,
          jobProgress: null,
          controllerConnectionChallenge: result,
          loading: false,
        });
        return;
      }
      if (result.status === 'cancelled') {
        set({
          sessionState: 'disconnected',
          connectedPort: null,
          controllerConnectionChallenge: null,
          loading: false,
        });
        return;
      }
      let status = null;
      try {
        status = await machineService.getMachineStatus();
      } catch {
        // The polling hook will retry; connection itself already succeeded.
      }
      const sessionState = status?.run_state === 'alarm' ? 'alarm' : result.session_state;
      set({
        sessionState,
        connectedPort: controllerEndpointDisplayName(result.endpoint),
        machineStatus: status,
        machineCoordinatesValid: false,
        jobProgress: null,
        controllerConnectionChallenge: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      await rememberSuccessfulConnection(result.endpoint, controllerSelection);
      notifySuccess(i18n.t('notifications.machine.connected_to', { name: controllerEndpointDisplayName(result.endpoint) }));
    } catch (e) {
      const msg = String(e);
      if (isAlreadyConnectedError(e)) {
        await get().hydrateSession();
        set({ error: null, loading: false, controllerConnectionChallenge: null });
        notifySuccess(i18n.t('notifications.machine.using_existing_connection'));
        return;
      }
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  connectManually: async (portName, baudRate, confirmedSValueMax) => {
    beginConnectionChange();
    set({ loading: true, error: null });
    try {
      if (get().connectionPreview) {
        set({ connectionPreview: false });
      }
      const result = await machineService.connectSerialManually(
        portName,
        baudRate,
        'grbl',
        confirmedSValueMax,
      );
      if (result.status !== 'connected') {
        set({ sessionState: 'disconnected', connectedPort: null, loading: false });
        return;
      }
      let status = null;
      try {
        status = await machineService.getMachineStatus();
      } catch {
        // The polling hook will retry; connection itself already succeeded.
      }
      const sessionState = status?.run_state === 'alarm' ? 'alarm' : result.session_state;
      set({
        sessionState,
        connectedPort: controllerEndpointDisplayName(result.endpoint),
        machineStatus: status,
        machineCoordinatesValid: false,
        jobProgress: null,
        controllerConnectionChallenge: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      // Not remembered as the profile's connection: a manual connection is a
      // way around a failing one, and the next normal Connect must not change.
      notifySuccess(i18n.t('notifications.machine.connected_to', { name: controllerEndpointDisplayName(result.endpoint) }));
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false, sessionState: 'disconnected', connectedPort: null });
      notifyError(msg);
    }
  },

  connectNetwork: async (host, port, selection) => {
    beginConnectionChange();
    set({ loading: true, error: null });
    try {
      if (get().connectionPreview) {
        set({ connectionPreview: false });
      }
      const controllerSelection = selection ?? get().controllerSelection;
      set({ controllerSelection });
      const result = await machineService.beginNetworkControllerConnection(
        host,
        port,
        controllerSelection,
      );
      if (result.status === 'challenge') {
        set({
          sessionState: 'disconnected',
          connectedPort: null,
          machineStatus: null,
          machineCoordinatesValid: false,
          jobProgress: null,
          controllerConnectionChallenge: result,
          loading: false,
        });
        return;
      }
      if (result.status === 'cancelled') {
        set({
          sessionState: 'disconnected',
          connectedPort: null,
          controllerConnectionChallenge: null,
          loading: false,
        });
        return;
      }
      let status = null;
      try {
        status = await machineService.getMachineStatus();
      } catch {
        // The polling hook will retry; connection itself already succeeded.
      }
      const sessionState = status?.run_state === 'alarm' ? 'alarm' : result.session_state;
      const endpointName = controllerEndpointDisplayName(result.endpoint);
      set({
        sessionState,
        connectedPort: endpointName,
        machineStatus: status,
        machineCoordinatesValid: false,
        jobProgress: null,
        controllerConnectionChallenge: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      await rememberSuccessfulConnection(result.endpoint, controllerSelection);
      notifySuccess(i18n.t('notifications.machine.connected_to', { name: endpointName }));
    } catch (e) {
      const msg = String(e);
      if (isAlreadyConnectedError(e)) {
        await get().hydrateSession();
        set({ error: null, loading: false, controllerConnectionChallenge: null });
        notifySuccess(i18n.t('notifications.machine.using_existing_connection'));
        return;
      }
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  pairXToolV2: async (host, port) => {
    beginConnectionChange();
    set({ loading: true, error: null });
    try {
      if (get().connectionPreview) {
        set({ connectionPreview: false });
      }
      const controllerSelection: ControllerSelection = {
        mode: 'known_driver',
        driver: 'xtool_v2',
      };
      set({ controllerSelection });
      const result = await machineService.pairXToolV2(host, port);
      if (result.status !== 'connected') {
        set({ sessionState: 'disconnected', connectedPort: null, loading: false });
        return;
      }
      let status = null;
      try {
        status = await machineService.getMachineStatus();
      } catch {
        // Polling will retry.
      }
      const sessionState = status?.run_state === 'alarm' ? 'alarm' : result.session_state;
      const endpointName = controllerEndpointDisplayName(result.endpoint);
      set({
        sessionState,
        connectedPort: endpointName,
        machineStatus: status,
        machineCoordinatesValid: false,
        jobProgress: null,
        controllerConnectionChallenge: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      void get().loadProfiles();
      await rememberSuccessfulConnection(result.endpoint, controllerSelection);
      notifySuccess(i18n.t('notifications.machine.connected_to', { name: endpointName }));
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  xtoolV2Measure: async (xMm, yMm) => {
    set({ loading: true, error: null });
    try {
      const result = await machineService.xtoolV2Measure(xMm, yMm);
      set({ loading: false });
      void get().loadProfiles();
      if (useProjectStore.getState().project) {
        void useProjectStore.getState().setMaterialHeight(result.material_height_mm);
      }
      notifySuccess(
        `${i18n.t('panels.machine.laser.xtool_v2_measure')}: ${result.material_height_mm.toFixed(1)} mm`,
      );
      return result;
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false });
      notifyError(msg);
      return null;
    }
  },

  captureXToolV2Camera: async (cameraKind) => {
    set({ loading: true, error: null });
    try {
      await machineService.captureXToolV2Camera(cameraKind);
      set({ loading: false });
      void useCameraStore.getState().refreshOverlayState();
      notifySuccess(i18n.t('panels.machine.laser.xtool_v2_camera'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  captureAliencellCamera: async () => {
    set({ loading: true, error: null });
    try {
      await machineService.captureAliencellCamera();
      set({ loading: false });
      void useCameraStore.getState().refreshOverlayState();
      notifySuccess(i18n.t('panels.machine.laser.xtool_v2_camera'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  connectUsb: async (device) => {
    beginConnectionChange();
    set({ loading: true, error: null });
    try {
      if (get().connectionPreview) {
        set({ connectionPreview: false });
      }
      const controllerSelection: ControllerSelection = {
        mode: 'known_driver',
        driver: 'lihuiyu',
      };
      set({ controllerSelection });
      const result = await machineService.beginUsbControllerConnection(device, controllerSelection);
      if (result.status !== 'connected') {
        throw new Error(i18n.t('notifications.machine.lihuiyu_incomplete'));
      }
      let status = null;
      try {
        status = await machineService.getMachineStatus();
      } catch {
        // The polling hook will retry; connection itself already succeeded.
      }
      const endpointName = controllerEndpointDisplayName(result.endpoint);
      set({
        sessionState: result.session_state,
        connectedPort: endpointName,
        machineStatus: status,
        machineCoordinatesValid: false,
        jobProgress: null,
        controllerConnectionChallenge: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      notifySuccess(i18n.t('notifications.machine.connected_to', { name: endpointName }));
    } catch (e) {
      const msg = String(e);
      if (isAlreadyConnectedError(e)) {
        await get().hydrateSession();
        set({ error: null, loading: false, controllerConnectionChallenge: null });
        notifySuccess(i18n.t('notifications.machine.using_existing_connection'));
        return;
      }
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  refreshJczUsbDevices: async () => {
    if (get().connectionPreview) {
      set({ availableJczUsbDevices: [], error: null });
      return;
    }
    try {
      const devices = await machineService.listJczUsbDevices();
      set({ availableJczUsbDevices: devices, error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  connectJczGalvo: async (device, options) => {
    beginConnectionChange();
    set({ loading: true, error: null });
    try {
      if (get().connectionPreview) {
        set({ connectionPreview: false });
      }
      const controllerSelection: ControllerSelection = {
        mode: 'known_driver',
        driver: 'jcz_galvo',
      };
      set({ controllerSelection });
      const result = await machineService.beginUsbControllerConnection(
        device,
        controllerSelection,
        options,
      );
      if (result.status !== 'connected') {
        throw new Error(i18n.t('notifications.machine.galvo_incomplete'));
      }
      let status = null;
      try {
        status = await machineService.getMachineStatus();
      } catch {
        // The polling hook will retry; connection itself already succeeded.
      }
      const endpointName = controllerEndpointDisplayName(result.endpoint);
      set({
        sessionState: result.session_state,
        connectedPort: endpointName,
        machineStatus: status,
        machineCoordinatesValid: false,
        jobProgress: null,
        controllerConnectionChallenge: null,
        galvoFirstUsePrompt: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      // The connection stores the galvo setup on the active profile.
      void get().loadProfiles();
      notifySuccess(i18n.t('notifications.machine.connected_to', { name: endpointName }));
    } catch (e) {
      const msg = String(e);
      if (isGalvoFirstUseAcknowledgementRequired(e)) {
        // Not a failure: the board has been identified and nothing else was
        // sent. Ask the user, then connect again with their answer.
        set({ galvoFirstUsePrompt: { device, options }, error: null, loading: false });
        return;
      }
      if (isAlreadyConnectedError(e)) {
        await get().hydrateSession();
        set({ error: null, loading: false, controllerConnectionChallenge: null });
        notifySuccess(i18n.t('notifications.machine.using_existing_connection'));
        return;
      }
      set({ error: msg, loading: false, galvoFirstUsePrompt: null });
      notifyError(msg);
    }
  },

  acceptGalvoFirstUse: async () => {
    const prompt = get().galvoFirstUsePrompt;
    if (!prompt) return;
    set({ galvoFirstUsePrompt: null });
    await get().connectJczGalvo(prompt.device, {
      ...prompt.options,
      first_use_acknowledged: true,
    });
  },

  dismissGalvoFirstUse: () => set({ galvoFirstUsePrompt: null }),

  setControllerSelection: (controllerSelection) => set({ controllerSelection }),

  continueControllerConnection: async (decision) => {
    const challenge = get().controllerConnectionChallenge;
    if (!challenge) return;
    set({ loading: true, error: null });
    try {
      const controllerSelection = get().controllerSelection;
      const result = await machineService.continueControllerConnection(
        challenge.attempt_id,
        controllerSelection,
        decision,
      );
      if (result.status === 'challenge') {
        set({ controllerConnectionChallenge: result, loading: false });
        return;
      }
      if (result.status === 'cancelled') {
        set({
          sessionState: 'disconnected',
          connectedPort: null,
          machineStatus: null,
          machineCoordinatesValid: false,
          controllerConnectionChallenge: null,
          loading: false,
        });
        return;
      }
      let status = null;
      try {
        status = await machineService.getMachineStatus();
      } catch {
        // The polling hook will retry; connection itself already succeeded.
      }
      const sessionState = status?.run_state === 'alarm' ? 'alarm' : result.session_state;
      set({
        sessionState,
        connectedPort: controllerEndpointDisplayName(result.endpoint),
        machineStatus: status,
        machineCoordinatesValid: false,
        jobProgress: null,
        controllerConnectionChallenge: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      await rememberSuccessfulConnection(result.endpoint, controllerSelection);
      notifySuccess(i18n.t('notifications.machine.connected_to', { name: controllerEndpointDisplayName(result.endpoint) }));
    } catch (e) {
      const msg = String(e);
      const challengeExpired =
        msg.toLowerCase().includes('decision expired') ||
        msg.toLowerCase().includes('no controller connection decision is pending');
      set({
        error: msg,
        loading: false,
        ...(challengeExpired ? { controllerConnectionChallenge: null } : {}),
      });
      notifyError(msg);
    }
  },

  disconnect: async () => {
    beginConnectionChange();
    if (get().connectionPreview) {
      set({
        connectionPreview: false,
        sessionState: 'disconnected',
        machineStatus: null,
        machineCoordinatesValid: false,
        connectedPort: null,
        controllerConnectionChallenge: null,
        capabilities: null,
        controllerSettings: null,
        runtimeControllerModel: null,
        jobProgress: null,
        error: null,
      });
      notifySuccess(i18n.t('notifications.machine.preview_disconnected'));
      return;
    }
    try {
      await machineService.disconnect();
      set({
        sessionState: 'disconnected',
        machineStatus: null,
        machineCoordinatesValid: false,
        connectedPort: null,
        controllerConnectionChallenge: null,
        capabilities: null,
        controllerSettings: null,
        runtimeControllerModel: null,
        jobProgress: null,
        error: null,
      });
      notifySuccess(i18n.t('notifications.machine.disconnected'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  loadRuntimeCapabilities: async () => {
    if (get().connectionPreview) {
      set({
        capabilities: PREVIEW_CAPABILITIES,
        controllerSettings: null,
        runtimeControllerModel: 'grbl',
      });
      return;
    }
    const generation = connectionGeneration;
    try {
      const runtime = await machineService.getMachineRuntimeState();
      if (isCurrentConnection(generation)) set({
        capabilities: runtime.capabilities ?? null,
        controllerSettings: runtime.controller_settings ?? null,
        runtimeControllerModel: runtime.controller_model ?? null,
        firstUseRuntime: runtime,
      });
    } catch {
      // Fail closed: unknown capabilities keep capability-gated controls off.
      if (isCurrentConnection(generation)) set({
        capabilities: null,
        controllerSettings: null,
        runtimeControllerModel: null,
      });
    }
  },

  setConnectionPreview: (enabled) => {
    if (enabled) {
      set({
        connectionPreview: true,
        sessionState: 'ready',
        machineStatus: makePreviewMachineStatus(),
        machineCoordinatesValid: true,
        connectedPort: PREVIEW_CONNECTED_PORT,
        controllerConnectionChallenge: null,
        capabilities: PREVIEW_CAPABILITIES,
        controllerSettings: null,
        runtimeControllerModel: 'grbl',
        jobProgress: null,
        loading: false,
        error: null,
      });
      notifySuccess(i18n.t('notifications.machine.preview_connected'));
      return;
    }
    set({
      connectionPreview: false,
      sessionState: 'disconnected',
      machineStatus: null,
      machineCoordinatesValid: false,
      connectedPort: null,
      controllerConnectionChallenge: null,
      capabilities: null,
      controllerSettings: null,
      runtimeControllerModel: null,
      jobProgress: null,
      error: null,
    });
    notifySuccess(i18n.t('notifications.machine.preview_disconnected'));
  },

  refreshStatus: async () => {
    if (get().connectionPreview) {
      set({
        sessionState: 'ready',
        machineStatus: get().machineStatus ?? makePreviewMachineStatus(),
        machineCoordinatesValid: true,
        error: null,
      });
      return;
    }
    const generation = connectionGeneration;
    try {
      const [status, machineCoordinatesValid] = await Promise.all([
        machineService.getMachineStatus(),
        machineService.getMachineCoordinatesValid().catch(() => false),
      ]);
      if (!isCurrentConnection(generation)) return;
      const currentState = get().sessionState;
      const sessionState =
        status.run_state === 'alarm'
          ? 'alarm'
          : currentState === 'alarm' && status.run_state === 'idle'
            ? 'ready'
            : currentState;
      set({ machineStatus: status, machineCoordinatesValid, sessionState, error: null });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  refreshSessionState: async () => {
    if (get().connectionPreview) {
      set({ sessionState: 'ready', machineCoordinatesValid: true, error: null });
      return;
    }
    const generation = connectionGeneration;
    try {
      const state = await machineService.getSessionState();
      if (!isCurrentConnection(generation)) return;
      set({ sessionState: state, error: null });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  hydrateSession: async () => {
    if (get().connectionPreview) {
      set({
        sessionState: 'ready',
        machineStatus: get().machineStatus ?? makePreviewMachineStatus(),
        machineCoordinatesValid: true,
        connectedPort: PREVIEW_CONNECTED_PORT,
        error: null,
      });
      return;
    }
    try {
      const generation = connectionGeneration;
      const state = await machineService.getSessionState();
      const activeStates: SessionState[] = ['ready', 'running', 'paused', 'alarm'];
      let status: MachineStatus | null = null;
      let machineCoordinatesValid = false;
      if (activeStates.includes(state)) {
        try {
          status = await machineService.getMachineStatus();
          machineCoordinatesValid = await machineService.getMachineCoordinatesValid();
        } catch {
          // Polling will retry once the UI has caught up to the backend session.
        }
      }
      const sessionState = status?.run_state === 'alarm' ? 'alarm' : state;
      if (!isCurrentConnection(generation)) return;
      set({
        sessionState,
        machineStatus: status,
        machineCoordinatesValid,
        connectedPort: activeStates.includes(sessionState) ? get().connectedPort : null,
        jobProgress: activeStates.includes(sessionState) ? get().jobProgress : null,
        capabilities: activeStates.includes(sessionState) ? get().capabilities : null,
        controllerSettings: activeStates.includes(sessionState) ? get().controllerSettings : null,
        runtimeControllerModel: activeStates.includes(sessionState) ? get().runtimeControllerModel : null,
        error: null,
      });
      if (activeStates.includes(sessionState)) {
        void get().loadRuntimeCapabilities();
      }
    } catch (e) {
      set({ error: String(e) });
    }
  },

  home: async () => {
    try {
      await machineService.home();
      await get().refreshStatus();
      await get().refreshSessionState();
      set({ error: null });
      notifySuccess(i18n.t('notifications.machine.homing_started'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  probeAutofocus: async () => {
    try {
      await machineService.probeAutofocus();
      set({ error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
    await get().refreshStatus();
    await get().refreshSessionState();
  },

  unlock: async () => {
    try {
      await machineService.unlock();
      await get().refreshStatus();
      await get().refreshSessionState();
      set({ error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  jog: async (xMm, yMm, feedRate, zMm = null, continuous = false) => {
    try {
      await machineService.jog(xMm, yMm, feedRate, zMm, continuous);
      await get().refreshStatus();
      await get().refreshSessionState();
      set({ error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  runPreflight: async () => {
    // Clear any prior report so a failed request can never fall through to Start
    // on stale data (laser safety).
    set({ loading: true, error: null, preflightReport: null });
    try {
      const report = await machineService.runPreflightCheck(
        sessionJobOptions(
          useUiStore.getState().jobOptions,
          useProjectStore.getState().selectedObjectIds,
        ),
      );
      set({ preflightReport: report, loading: false });
      return report;
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false, preflightReport: null });
      notifyError(msg);
      return null;
    }
  },

  startJob: async (allowAdvisories = false) => {
    // Unlock Web Audio synchronously inside the Start click gesture so the
    // completion/failure chime can play even when the window is in the background.
    unlockJobAudio();
    const launchGeneration = bumpJobLifecycleGeneration();
    firstUse.begin(get().activeProfileId,get().connectionPreview || get().sessionState!=='ready');
    set({ loading: true, error: null, activeJobPurpose: 'job', lastJobFailure: null });
    try {
      // A serial number steps in the backend when the job completes, never
      // here: a stopped or failed job must not use up a number.
      const progress = await machineService.startJob(
        sessionJobOptions(
          useUiStore.getState().jobOptions,
          useProjectStore.getState().selectedObjectIds,
        ),
        allowAdvisories,
        ...firstUse.captureArgs(),
      );
      if (get().jobLifecycleGeneration === launchGeneration) {
        set({ jobProgress: progress, loading: false });
      } else {
        set({ loading: false });
      }
    } catch (e) {
      const msg = String(e);
      firstUse.finish('startFailed',msg);
      set({
        error: msg,
        loading: false,
        ...(get().jobLifecycleGeneration === launchGeneration ? { activeJobPurpose: null } : {}),
      });
      notifyError(msg);
    }
  },

  frameJob: async (frameMode, selectedObjectIds, laserOnOverride = false, useVisibleSource) => {
    const frameProject = useProjectStore.getState().project;
    const generation = connectionGeneration;
    const stopGeneration = get().emergencyStopGeneration;
    const launchGeneration = bumpJobLifecycleGeneration();
    const speed = useUiStore.getState().moveWindowJogFeedRateMmMin;
    set({
      loading: true,
      error: null,
      activeJobPurpose: 'frame',
      lastJobFailure: null,
      frameNotice: null,
      framed: {
        frameId: null,
        projectId: frameProject?.metadata.project_id ?? null,
        project: frameProject,
        mode: frameMode ?? 'rectangular',
        selection: selectedObjectIds ?? null,
        speed,
      },
    });
    try {
      const progress = useVisibleSource !== undefined
        ? await machineService.frameJob(
            frameMode,
            selectedObjectIds,
            laserOnOverride,
            speed,
            useVisibleSource,
          )
        : await machineService.frameJob(
            frameMode,
            selectedObjectIds,
            laserOnOverride,
            speed,
          );
      if (!isCurrentConnection(generation)) return null;
      if (
        get().emergencyStopGeneration !== stopGeneration
        || get().jobLifecycleGeneration !== launchGeneration
      ) {
        set({ loading: false });
        return null;
      }
      const framed = get().framed;
      set({
        jobProgress: progress,
        loading: false,
        framed: framed && { ...framed, frameId: progress.continuous_frame?.id ?? null },
      });
      useNotificationStore
        .getState()
        .push(
          laserOnOverride
            ? i18n.t('notifications.framing_started_laser_on')
            : i18n.t('notifications.framing_started'),
          'info',
        );
      return progress;
    } catch (e) {
      const msg = backendErrorMessage(e);
      set({ error: msg, loading: false, activeJobPurpose: null, framed: null });
      const projectStore = useProjectStore.getState();
      const { profiles, activeProfileId } = get();
      const activeProfile = profiles.find((profile) => profile.id === activeProfileId);
      const startFrom = effectiveStartFrom(projectStore.project, activeProfile);
      const boundsError = formatWorkspaceBoundsError(
        e,
        projectStore.project ? { ...projectStore.project, start_from: startFrom } : null,
        useAppStore.getState().settings?.display_unit ?? 'mm',
      );
      const feedbackContext = {
        action: 'frame',
        feature: 'frame',
        frame_mode: frameMode,
        frame_laser_on: laserOnOverride,
        selected_object_count: selectedObjectIds?.length ?? 0,
        selected_bounds: selectedBounds(projectStore.project, selectedObjectIds),
        ...backendErrorReportContext(e),
      };
      if (boundsError) {
        if (frameProject === projectStore.project &&
          usePreviewStore.getState().offerArtworkRecovery(frameProject, boundsError)) {
          return null;
        }
        if (boundsError.sourceObjectId) {
          projectStore.selectObjects([boundsError.sourceObjectId]);
        }
        // Rotary always starts at the head, so Absolute Coords cannot help.
        const canUseAbsoluteCoordinates = startFrom !== 'absolute_coords'
          && !rotaryUsesCurrentPosition(activeProfile);
        useNotificationStore.getState().push(boundsError.message, 'error', {
          // The artwork is outside the workspace. That is for the user to fix.
          instruction: true,
          ...(canUseAbsoluteCoordinates
            ? {
                actionLabel: i18n.t('panels.machine.laser.start_from.absolute_coords'),
                onAction: () => {
                  void (async () => {
                    await useProjectStore.getState().setStartFrom('absolute_coords');
                    await get().frameJob(frameMode, selectedObjectIds, laserOnOverride, useVisibleSource);
                  })();
                },
                autoDismissMs: 12_000,
              }
            : {}),
          feedbackContext,
        });
      } else {
        useNotificationStore.getState().push(wrapBackendError(msg), 'error', { feedbackContext });
      }
      return null;
    }
  },

  refreshJobProgress: async () => {
    const generation = connectionGeneration;
    const stopGeneration = get().emergencyStopGeneration;
    const previousProgress = get().jobProgress;
    try {
      const progress = await machineService.getJobProgress();
      if (!isCurrentConnection(generation) ||
        get().emergencyStopGeneration !== stopGeneration ||
        get().jobProgress !== previousProgress) return;
      set({ jobProgress: progress, error: null });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  finishFraming: async (frameId) => {
    try {
      await machineService.finishFraming(frameId);
    } catch (e) {
      notifyError(backendErrorMessage(e));
    }
  },

  setFrameMode: (frameMode) => set({ frameMode }),
  setFramed: (framed) => set({ framed }),
  setFrameNotice: (frameNotice) => set({ frameNotice }),

  startBslFrame: async (projectId) => {
    useAutoStartStore.getState().stop(true);
    if (get().bslFrame) return;
    const frame = { id: crypto.randomUUID(), projectId };
    const mode = get().frameMode;
    const selection = frameSelection();
    set({
      bslFrame: frame,
      frameNotice: null,
      bslFrameError: null,
      framed: {
        frameId: frame.id,
        projectId,
        project: useProjectStore.getState().project,
        mode,
        selection,
        speed: 0,
      },
    });
    try {
      await machineService.previewBslFrame(projectId, mode, frame.id, selection ?? undefined);
    } catch (e) {
      // Kept here, not in the panel: the frame may end while the panel is closed.
      set({ bslFrameError: localizeBackendMessage(backendErrorMessage(e)) });
    } finally {
      if (get().bslFrame === frame) set({ bslFrame: null, framed: null, frameNotice: null });
    }
  },

  pauseJob: async () => {
    try {
      await machineService.pauseJob();
      set({ error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  resumeJob: async () => {
    try {
      await machineService.resumeJob();
      set({ error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  cancelJob: async () => {
    try {
      await machineService.cancelJob();
      // Keep jobProgress: polling picks up the cancelled terminal state and
      // useMachinePolling clears it after the 3s terminal display window.
      set({ error: null });
      get().clearStopWarning();
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      if (msg.includes('[emergency_stop_unconfirmed]')) {
        get().warnStopUnconfirmed(msg);
      } else {
        notifyError(msg);
      }
    }
  },

  loadProfiles: async () => {
    try {
      const profiles = await machineService.getMachineProfiles();
      if (!Array.isArray(profiles)) return;
      let activeProfileId = get().activeProfileId;
      try {
        const settings = await appService.getSettings();
        activeProfileId = settings.active_profile_id ?? null;
      } catch {
        if (activeProfileId && !profiles.some((profile) => profile.id === activeProfileId)) {
          activeProfileId = null;
        }
      }
      set({
        profiles,
        activeProfileId,
        error: null,
      });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  saveProfile: async (profile) => {
    const { activeProfileId: previousActiveProfileId, profiles: previousProfiles } = get();
    const previous = previousProfiles.find((candidate) => candidate.id === profile.id);
    const preference = profile.connection_preference;
    // A successful connection can have a custom rate. Only an explicit
    // change to the profile default should replace it on the next connection.
    const toSave = previous && previous.default_baud_rate !== profile.default_baud_rate
      && preference?.type === 'serial'
      ? { ...profile, connection_preference: { ...preference, baud_rate: profile.default_baud_rate } }
      : profile;
    suppressProfileEvent('profile.saved', profile.id);
    try {
      await machineService.saveMachineProfile(toSave);
      const profiles = await machineService.getMachineProfiles();
      let activeProfileId = get().activeProfileId;
      try {
        const settings = await appService.getSettings();
        activeProfileId = settings.active_profile_id ?? null;
      } catch {
        if (activeProfileId && !profiles.some((existing) => existing.id === activeProfileId)) {
          activeProfileId = null;
        }
      }
      set({
        profiles,
        activeProfileId,
        error: null,
      });
      const savedActiveProfile = activeProfileId
        ? profiles.find((candidate) => candidate.id === activeProfileId) ?? null
        : null;
      const previousCameraId = previous?.selected_camera_id ?? null;
      const nextCameraId = savedActiveProfile?.selected_camera_id ?? null;
      const cameraStore = useCameraStore.getState();
      const currentCameraId = cameraStore.selectedCameraId;
      const hasLoadedCameraState =
        currentCameraId !== null
        || cameraStore.overlayState !== null
        || cameraStore.calibration !== null
        || cameraStore.alignment !== null;
      const cameraChanged =
        (previousActiveProfileId !== activeProfileId && (nextCameraId !== null || hasLoadedCameraState))
        || (activeProfileId === profile.id && (
          (previous !== undefined ? previousCameraId !== nextCameraId : nextCameraId !== currentCameraId)
          || (currentCameraId !== null && currentCameraId !== nextCameraId)
          || (cameraStore.overlayState !== null && (cameraStore.overlayState.selected_camera_id ?? null) !== nextCameraId)
        ));
      if (
        previousActiveProfileId !== activeProfileId ||
        previousActiveProfileId === profile.id ||
        activeProfileId === profile.id
      ) {
        if (activeProfileId === profile.id && useProjectStore.getState().project) {
          await useProjectStore.getState().bindMachineProfile();
        }
        if (cameraChanged) {
          await useCameraStore.getState().syncActiveProfileCamera(nextCameraId);
        }
        invalidateMachinePreview();
      }
    } catch (e) {
      releaseSuppressedProfileEvent('profile.saved', profile.id);
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      throw e;
    }
  },

  deleteProfile: async (profileId) => {
    const previousActiveProfileId = get().activeProfileId;
    suppressProfileEvent('profile.deleted', profileId);
    try {
      await machineService.deleteMachineProfile(profileId);
      const profiles = await machineService.getMachineProfiles();
      let activeProfileId = get().activeProfileId;
      try {
        const settings = await appService.getSettings();
        activeProfileId = settings.active_profile_id ?? null;
      } catch {
        if (activeProfileId && !profiles.some((profile) => profile.id === activeProfileId)) {
          activeProfileId = null;
        }
      }
      set({
        profiles,
        activeProfileId,
        error: null,
      });
      if (previousActiveProfileId !== activeProfileId || previousActiveProfileId === profileId) {
        if (previousActiveProfileId !== activeProfileId) {
          const nextActiveProfile = activeProfileId
            ? profiles.find((candidate) => candidate.id === activeProfileId) ?? null
            : null;
          const nextCameraId = nextActiveProfile?.selected_camera_id ?? null;
          const cameraStore = useCameraStore.getState();
          const hasLoadedCameraState =
            cameraStore.selectedCameraId !== null
            || cameraStore.overlayState !== null
            || cameraStore.calibration !== null
            || cameraStore.alignment !== null;
          if (nextCameraId !== null || hasLoadedCameraState) {
            await useCameraStore.getState().syncActiveProfileCamera(nextCameraId);
          }
        }
        invalidateMachinePreview();
      }
    } catch (e) {
      releaseSuppressedProfileEvent('profile.deleted', profileId);
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      throw e;
    }
  },

  setActiveProfile: async (profileId) => {
    suppressProfileEvent(
      profileId === null ? 'profile.deactivated' : 'profile.activated',
      profileId,
    );
    try {
      await machineService.setActiveProfile(profileId);
      set({ activeProfileId: profileId, error: null });
      if (profileId !== null && useProjectStore.getState().project) {
        await useProjectStore.getState().bindMachineProfile();
      }
      // The overlay state says which camera the new profile uses, so it is
      // read before the calibration and alignment that belong to that camera.
      await Promise.all([
        useCameraStore.getState().refreshDevices(),
        useCameraStore.getState().refreshOverlayState(),
      ]);
      await Promise.all([
        useCameraStore.getState().refreshCalibration(),
        useCameraStore.getState().refreshAlignment(),
      ]);
      invalidateMachinePreview();
    } catch (e) {
      releaseSuppressedProfileEvent(
        profileId === null ? 'profile.deactivated' : 'profile.activated',
        profileId,
      );
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  refreshDiscoveryState: async () => {
    try {
      const discoveryState = await discoveryService.getDiscoveryState();
      set({ discoveryState, error: null });
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  startDiscovery: async () => {
    set({ loading: true, error: null });
    try {
      const discoveryState = await discoveryService.startDiscovery();
      set({ discoveryState, loading: false });
      notifySuccess(i18n.t('notifications.machine.discovery_started'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  cancelDiscovery: async () => {
    try {
      const discoveryState = await discoveryService.cancelDiscovery();
      set({ discoveryState, error: null });
      notifySuccess(i18n.t('notifications.machine.discovery_cancelled'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  connectCandidate: async (candidateId) => {
    beginConnectionChange();
    const recordId = `bsl-connect-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
    set({ loading: true, error: null, lastConnectRecordId: null });
    try {
      const state = await discoveryService.connectCandidate(candidateId, recordId);
      const candidate = get().discoveryState.candidates.find((item) => item.id === candidateId);
      set({
        sessionState: state,
        connectedPort: candidate?.identity.port_name
          ?? (candidate?.identity.usb_path ? candidate.identity.display_name : null),
        machineCoordinatesValid: false,
        lastConnectRecordId: null,
        loading: false,
      });
      void get().loadRuntimeCapabilities();
      notifySuccess(i18n.t('notifications.machine.connected_discovered'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false, lastConnectRecordId: recordId });
      notifyError(msg);
    }
  },

  bootstrapProfileFromCandidate: async (candidateId, profileName) => {
    set({ loading: true, error: null });
    try {
      const profile = await discoveryService.bootstrapProfile(candidateId, profileName, true);
      const profiles = await machineService.getMachineProfiles();
      set({ profiles, activeProfileId: profile.id, loading: false });
      invalidateMachinePreview();
      notifySuccess(i18n.t('notifications.machine.profile_from_discovery'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg, loading: false });
      notifyError(msg);
    }
  },

  adoptBslMachine: async (profile) => {
    const profiles = await machineService.getMachineProfiles();
    set({ profiles, activeProfileId: profile.id, error: null });
    // Size the open drawing to the new machine, as switching machines does.
    if (useProjectStore.getState().project) {
      await useProjectStore.getState().bindMachineProfile();
    }
    invalidateMachinePreview();
    notifySuccess(i18n.t('dialog.device_settings.bsl_setup_added', { name: profile.name }));
  },

  warnStopUnconfirmed: (message) => {
    get().clearStopWarning();
    stopWarningId = useNotificationStore.getState().push(wrapBackendError(message), 'error', {
      autoDismissMs: null,
    });
  },

  clearStopWarning: () => {
    if (stopWarningId) useNotificationStore.getState().dismiss(stopWarningId);
    stopWarningId = null;
  },

  emergencyStop: async (sentMessage) => {
    const remote = useRemoteHostStore.getState().enabled;
    // A click handler may pass its event here, so only a string counts.
    const sent = typeof sentMessage === 'string'
      ? sentMessage : i18n.t('notifications.machine.estop_sent');
    // Stop clears the job's progress, so keep the pass a sliced job reached.
    // On a remote host the job's progress is in that host's snapshot.
    const progress = remote
      ? useRemoteHostStore.getState().snapshot?.progress
      : get().jobProgress;
    const stoppedPass = progress?.state !== 'completed' ? progress?.depth_pass : undefined;
    // Invalidate UI preparation and any in-flight job launch before waiting for the backend stop request.
    const stopGeneration = bumpJobLifecycleGeneration();
    set({
      emergencyStopGeneration: get().emergencyStopGeneration + 1,
      showPreflightDialog: false,
    });
    try {
      const frame = get().bslFrame;
      await machineService.emergencyStop();
      get().clearStopWarning();
      if (!remote && frame?.pointer && get().bslFrame === frame) set({ bslFrame: null });
      if (remote) {
        notifySuccess(sent);
        if (stoppedPass) notifyDepthPassStopped(stoppedPass);
        return;
      }
      const sessionState = await machineService.getSessionState().catch(() => null);
      if (sessionState === 'disconnected') {
        set({
          sessionState: 'disconnected',
          machineStatus: null,
          connectedPort: null,
          capabilities: null,
          controllerSettings: null,
          runtimeControllerModel: null,
          jobProgress: null,
          activeJobPurpose: null,
          machineCoordinatesValid: false,
          error: null,
        });
        useNotificationStore
          .getState()
          .push(
            i18n.t('notifications.machine.estop_resent_disconnected'),
            'warning',
          );
      } else {
        // The stop event normally clears the job first. Only apply this
        // fallback if neither a new launch nor an event overtook either await.
        if (get().jobLifecycleGeneration === stopGeneration) {
          set({
            jobProgress: null,
            activeJobPurpose: null,
            machineCoordinatesValid: false,
            error: null,
          });
        }
        notifySuccess(sent);
      }
      if (stoppedPass) notifyDepthPassStopped(stoppedPass);
    } catch (e) {
      const msg = String(e);
      const unconfirmed = msg.includes('[emergency_stop_unconfirmed]');
      set({
        error: msg,
        ...(unconfirmed
          ? {
              sessionState: 'disconnected' as SessionState,
              machineStatus: null,
              connectedPort: null,
              capabilities: null,
              controllerSettings: null,
              runtimeControllerModel: null,
              jobProgress: null,
              activeJobPurpose: null,
              machineCoordinatesValid: false,
            }
          : {}),
      });
      if (unconfirmed) {
        get().warnStopUnconfirmed(msg);
      } else {
        notifyError(msg);
      }
    }
  },

  setWorkOrigin: async () => {
    try {
      const pos = await machineService.setWorkOrigin();
      set({ error: null });
      // Backend stored user_origin + pushed undo snapshot; sync local state + invalidate
      const { useProjectStore } = await import('./projectStore');
      const project = useProjectStore.getState().project;
      if (project) {
        useProjectStore.setState({
          project: { ...project, user_origin: pos, dirty: true },
        });
        const { usePreviewStore } = await import('./previewStore');
        usePreviewStore.getState().invalidate();
        const { useUndoStore } = await import('./undoStore');
        await useUndoStore.getState().refresh();
      }
      notifySuccess(i18n.t('notifications.machine.user_origin_set', { x: pos[0].toFixed(1), y: pos[1].toFixed(1) }));
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  resetWorkOrigin: async () => {
    try {
      await machineService.resetWorkOrigin();
      set({ error: null });
      // Clear user_origin on the project store, invalidate preview, refresh undo
      const { useProjectStore } = await import('./projectStore');
      const project = useProjectStore.getState().project;
      if (project) {
        useProjectStore.setState({
          project: { ...project, user_origin: null, dirty: true },
        });
      }
      const { usePreviewStore } = await import('./previewStore');
      usePreviewStore.getState().invalidate();
      const { useUndoStore } = await import('./undoStore');
      await useUndoStore.getState().refresh();
      notifySuccess(i18n.t('notifications.machine.user_origin_cleared'));
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  setFrameSelectedOnly: (val) => set({ frameSelectedOnly: val }),

  openPreflightDialog: () => set({ showPreflightDialog: true }),
  closePreflightDialog: () => set({ showPreflightDialog: false }),
}));

/** Reject late pointer replies after a stop, disconnect or terminal job event. */
export function galvoFrameGuard() {
  const connection = connectionGeneration;
  const { emergencyStopGeneration, jobLifecycleGeneration } = useMachineStore.getState();
  return () => {
    const current = useMachineStore.getState();
    return isCurrentConnection(connection) &&
      current.emergencyStopGeneration === emergencyStopGeneration &&
      current.jobLifecycleGeneration === jobLifecycleGeneration;
  };
}

/** Static BSL frames continue after the IPC resolves, without a job ID. */
export async function startPointerFrame(
  pointer: 'crosshair' | 'rotary',
  start: () => Promise<JobProgress | null>,
) {
  useAutoStartStore.getState().stop(true);
  const state = useMachineStore.getState();
  if (state.bslFrame) return;
  const valid = galvoFrameGuard();
  const frame = state.runtimeControllerModel === 'bsl'
    ? { id: crypto.randomUUID(), projectId: useProjectStore.getState().project?.metadata.project_id ?? '', pointer }
    : null;
  if (frame) useMachineStore.setState({ bslFrame: frame, framed: null, bslFrameError: null });
  try {
    const progress = await start();
    if (!valid()) return;
    if (progress) useMachineStore.setState({ jobProgress: progress, activeJobPurpose: 'frame' });
    return progress;
  } catch (err) {
    if (frame && useMachineStore.getState().bslFrame === frame) {
      useMachineStore.setState({ bslFrame: null });
    }
    throw err;
  }
}

export function bumpJobLifecycleGeneration(): number {
  const next = useMachineStore.getState().jobLifecycleGeneration + 1;
  useMachineStore.setState({ jobLifecycleGeneration: next });
  return next;
}

// Backend events and preview-mode changes also replace connection state.
useMachineStore.subscribe((state, previous) => {
  if ((state.sessionState === 'disconnected') !== (previous.sessionState === 'disconnected')
    || state.connectionPreview !== previous.connectionPreview
    || state.connectedPort !== previous.connectedPort) {
    beginConnectionChange();
    if (state.bslFrame?.pointer) useMachineStore.setState({ bslFrame: null });
    if (state.bslLiftStepMm !== 10) useMachineStore.setState({ bslLiftStepMm: 10 });
  }
});

// Diagnostic observation never issues a machine command.
useMachineStore.subscribe((s,previous)=>{
  if (s.activeProfileId!==previous.activeProfileId || s.connectionPreview!==previous.connectionPreview
    || s.connectedPort!==previous.connectedPort || (s.sessionState==='disconnected' && previous.sessionState!=='disconnected')) {
    firstUse.connectionChanged();
    if (s.sessionState==='disconnected' || s.connectionPreview) useMachineStore.setState({firstUseRuntime:undefined});
    return;
  }
  if (s.sessionState !== previous.sessionState || s.machineStatus?.run_state !== previous.machineStatus?.run_state)
    firstUse.machineEvent(s.sessionState, s.machineStatus?.run_state ?? 'unknown');
  if (s.activeJobPurpose==='job' && s.jobProgress && previous.jobProgress!==s.jobProgress)
    firstUse.progress(s.jobProgress);
});

firstUse.useFirstUse.subscribe((session,previous)=>{
  if (session.review && previous.current && !session.current)
    useNotificationStore.getState().push(i18n.t('firstUse.ready'),'info');
});
