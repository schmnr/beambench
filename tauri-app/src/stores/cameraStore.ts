import i18n from '../i18n';
import { create } from 'zustand';
import type {
  AlignmentPointSet,
  CalibrationPointSet,
  CameraAgentState,
  CameraAlignment,
  CameraCalibration,
  CameraDeviceInfo,
  CameraOverlayState,
  SimilarityTransform,
} from '../types/camera';
import type { Workspace } from '../types/project';
import { fitCameraOverlayToWorkspace, frameMatchesSavedMapping } from '../canvas/cameraOverlay';
import { clampCameraTone, loadCameraTone, saveCameraTone, type CameraTone } from '../canvas/cameraTone';
import {
  captureBrowserCameraFrame,
  disposeBrowserCameraSession,
  type BrowserCameraCaptureStage,
  type CameraCaptureSize,
} from '../services/browserCameraCapture';
import { cameraService } from '../services/cameraService';
import { useNotificationStore } from './notificationStore';
import { useMachineStore } from './machineStore';
import { wrapBackendError } from '../i18n/errors';
import { isLinuxPlatform } from '../utils/platform';

const BSL_FACTORY_CAMERA_SIZE = { width: 3264, height: 2448, native: true };

export const BSL_FACTORY_CAMERA_NAME = 'LP-OCM-G160U2C-J';

export function matchesCameraDevice(
  device: Pick<CameraDeviceInfo, 'camera_id' | 'legacy_camera_ids'>,
  cameraId: string | null | undefined,
): boolean {
  if (!cameraId) return false;
  return device.camera_id === cameraId || Boolean(device.legacy_camera_ids?.includes(cameraId));
}

export async function captureProfileCameraFrame(
  device: CameraDeviceInfo,
  devices: CameraDeviceInfo[],
  onStage?: (stage: BrowserCameraCaptureStage) => void,
) {
  const { profiles, activeProfileId } = useMachineStore.getState();
  const profile = profiles.find((candidate) => candidate.id === activeProfileId);
  const isBslFactoryCamera = profile?.firmware_type === 'bsl' && device.display_name === BSL_FACTORY_CAMERA_NAME;
  const overlay = await cameraService.getOverlayState();
  const matchesDevice = matchesCameraDevice(device, overlay?.selected_camera_id);
  const savedAlignment = matchesDevice ? overlay?.alignment ?? null : null;
  const savedCalibration = matchesDevice ? overlay?.calibration ?? null : null;
  const sized = (savedAlignment?.image_width_px && savedAlignment?.image_height_px ? savedAlignment : null)
    ?? (savedCalibration?.image_width_px && savedCalibration?.image_height_px ? savedCalibration : null);
  const width = sized?.image_width_px;
  const height = sized?.image_height_px;
  let size: CameraCaptureSize | undefined;
  if (width && height) {
    size = {
      width,
      height,
      native: isBslFactoryCamera
        && width === BSL_FACTORY_CAMERA_SIZE.width
        && height === BSL_FACTORY_CAMERA_SIZE.height,
    };
  } else if (isBslFactoryCamera && !savedAlignment && !savedCalibration) {
    // The laser's factory lens calibration uses this native 4:3 sensor mode.
    // Preserve a user's existing alignment, including older un-sized overlays.
    size = BSL_FACTORY_CAMERA_SIZE;
  }
  // Without a size, an older alignment was made in the default widescreen picture.
  const wholePicture = !size && !savedAlignment && !savedCalibration;
  return captureBrowserCameraFrame(device, devices, { size, wholePicture, onStage });
}

/**
 * One fresh image for autofocus, in the sensor mode the machine's height
 * table was made in. It is not kept and does not change the camera overlay.
 */
export function captureBslFocusFrame(device: CameraDeviceInfo, devices: CameraDeviceInfo[], focusRun: AbortSignal) {
  return captureBrowserCameraFrame(device, devices, { size: BSL_FACTORY_CAMERA_SIZE, settleFrames: 6, focusRun });
}

const notifyError = (msg: string) => useNotificationStore.getState().push(wrapBackendError(msg), 'error');
const notifySuccess = (msg: string) => useNotificationStore.getState().push(msg, 'success');

export type CameraCaptureStage =
  | 'idle'
  | BrowserCameraCaptureStage
  | 'saving'
  | 'success'
  | 'error';

interface CameraStoreState {
  focusRun: AbortSignal | null;
  devices: CameraDeviceInfo[];
  selectedCameraId: string | null;
  overlayState: CameraOverlayState | null;
  overlayVisible: boolean;
  overlayOpacity: number;
  /** Exposure and Shadows of the camera picture on screen. Kept on this computer. */
  overlayTone: CameraTone;
  draftOverlayTransform: SimilarityTransform | null;
  draftOverlayBaseTransform: SimilarityTransform | null;
  overlayAdjustMode: boolean;
  overlayDraftDirty: boolean;
  calibration: CameraCalibration | null;
  alignment: CameraAlignment | null;
  /** Temporary canvas placement while reviewing a solve, never persisted. */
  alignmentPreview: { frameId: string; alignment: CameraAlignment } | null;
  loading: boolean;
  captureStage: CameraCaptureStage;
  error: string | null;
  /**
   * The area a pattern line-up measured, x, y, width, height in mm, while its
   * result is shown in the Align Camera dialog and for a while after Save. It is in the alignment's own
   * frame: the work area, or with `measuredAreaField` that centred field.
   * The canvas applies the same centring as the camera picture when drawing.
   */
  measuredArea: [number, number, number, number] | null;
  /** The pattern alignment's `centered_bed_mm`, when it measured in a centred field. */
  measuredAreaField: [number, number] | null;
  /** Whether the outline is one left on the canvas after its result was saved. */
  measuredAreaLingers: boolean;
  /** Outline the measured area of a pattern line-up result, or clear it with null. */
  showMeasuredArea: (alignment: CameraAlignment | null) => void;
  /**
   * Keep the measured area of a just-saved pattern alignment on the canvas,
   * where the person can see it, for about 15 seconds or until the next
   * press on the canvas.
   */
  lingerMeasuredArea: (alignment: CameraAlignment) => void;
  /** Put away an outline left after Save; a result still shown stays. */
  endLingeringMeasuredArea: () => void;
  refreshDevices: () => Promise<void>;
  selectCamera: (cameraId: string | null) => Promise<void>;
  setNetworkCameraUrl: (url: string | null) => Promise<boolean>;
  syncActiveProfileCamera: (nextCameraId?: string | null) => Promise<void>;
  refreshOverlayState: () => Promise<void>;
  setOverlayVisible: (visible: boolean) => void;
  toggleOverlayVisible: () => void;
  setOverlayOpacity: (opacity: number) => void;
  setOverlayTone: (tone: Partial<CameraTone>) => void;
  refreshCalibration: () => Promise<void>;
  refreshAlignment: () => Promise<void>;
  captureFrame: (workspace?: Workspace | null) => Promise<void>;
  beginOverlayAdjust: (workspace?: Workspace | null) => void;
  exitOverlayAdjust: () => void;
  fitDraftOverlayToWorkspace: (workspace?: Workspace | null) => void;
  setDraftOverlayTransform: (transform: SimilarityTransform, dirty?: boolean) => void;
  commitDraftOverlayTransform: () => Promise<void>;
  saveDraftAlignment: () => Promise<void>;
  discardDraftOverlay: () => void;
  solveCalibration: (cameraId: string, points: CalibrationPointSet) => Promise<CameraCalibration>;
  saveCalibration: (cameraId: string, calibration: CameraCalibration) => Promise<void>;
  resetCalibration: () => Promise<boolean>;
  solveAlignment: (points: AlignmentPointSet, physicalBed?: boolean) => Promise<CameraAlignment>;
  saveAlignment: (alignment: CameraAlignment) => Promise<void>;
  /**
   * Redraw the saved pattern line-up for material this thick (mm). Resolves
   * false, after showing the reason, when it was refused.
   */
  setMaterialThickness: (thicknessMm: number) => Promise<boolean>;
  /** Take over an alignment the backend measured and saved by itself. */
  adoptSavedAlignment: (alignment: CameraAlignment) => Promise<void>;
  resetAlignment: () => Promise<boolean>;
}

export function selectAlignmentPreview(state: CameraStoreState) {
  const preview = state.alignmentPreview;
  return preview && preview.frameId === state.overlayState?.frame?.handle_id ? preview.alignment : null;
}

function applyAgentState(state: CameraAgentState) {
  return {
    overlayState: {
      centered_bed_mm: state.centered_bed_mm,
      selected_camera_id: state.selected_camera_id,
      frame: state.frame,
      calibration: state.calibration,
      alignment: state.alignment,
      overlay_ready: state.overlay_ready,
    },
    selectedCameraId: state.selected_camera_id,
    calibration: state.calibration,
    alignment: state.alignment,
    overlayVisible: state.display.overlay_visible,
    overlayOpacity: state.display.overlay_opacity,
    draftOverlayTransform: state.display.draft_overlay_transform,
    draftOverlayBaseTransform: state.display.draft_base_transform,
    overlayAdjustMode: state.display.overlay_adjust_mode,
    overlayDraftDirty: state.display.draft_dirty,
    error: null,
  };
}

/**
 * Bumped when a camera is selected. Camera replies that started before a newer
 * selection belong to the previous camera and are discarded.
 */
let selectionGeneration = 0;
let captureRequest = 0;

/** Only the latest local or API capture owns the shared progress indicator. */
export function claimCameraCapture() {
  const request = ++captureRequest;
  return () => request === captureRequest;
}


/** How long the measured area stays on the canvas after Save. */
export const MEASURED_AREA_LINGER_MS = 15_000;
let measuredAreaTimer: ReturnType<typeof setTimeout> | null = null;

function stopMeasuredAreaTimer() {
  if (measuredAreaTimer !== null) clearTimeout(measuredAreaTimer);
  measuredAreaTimer = null;
}

function measuredAreaOf(alignment: CameraAlignment | null) {
  const area = alignment?.pattern_fit?.measured_area_mm ?? null;
  return {
    measuredArea: area ? [...area] as [number, number, number, number] : null,
    measuredAreaField: area && alignment?.centered_bed_mm ? [...alignment.centered_bed_mm] as [number, number] : null,
  };
}

/** Counts Material thickness saves, so only the newest one's answer is shown. */
let thicknessRequest = 0;

function captureCameraSelection(): () => boolean {
  const generation = selectionGeneration;
  const cameraId = useCameraStore.getState().selectedCameraId;
  const profileId = useMachineStore.getState().activeProfileId;
  return () => generation === selectionGeneration
    && cameraId === useCameraStore.getState().selectedCameraId
    && profileId === useMachineStore.getState().activeProfileId;
}

// A display refresh or an earlier save can finish during a new drag.
// Keep the current draft while accepting the rest of the camera state.
function applyOverlayReply(state: CameraAgentState, requestedDraft: SimilarityTransform | null) {
  const current = useCameraStore.getState();
  const next = applyAgentState(state);
  if (current.draftOverlayTransform === requestedDraft) return next;
  return {
    ...next,
    draftOverlayTransform: current.draftOverlayTransform,
    draftOverlayBaseTransform: current.draftOverlayBaseTransform,
    overlayAdjustMode: current.overlayAdjustMode,
    overlayDraftDirty: current.overlayDraftDirty,
    overlayVisible: current.overlayVisible,
  };
}

function syncActiveProfileFromBackend() {
  if (useMachineStore.getState().activeProfileId === null) return;
  void useMachineStore.getState().loadProfiles();
}

function activeSavedMappingForFrame(
  state: Pick<CameraStoreState, 'overlayState' | 'alignment' | 'calibration'>,
) {
  const frame = state.overlayState?.frame ?? null;
  const savedAlignment = state.alignment ?? state.overlayState?.alignment ?? null;
  const savedCalibration = state.calibration ?? state.overlayState?.calibration ?? null;
  const applies = Boolean(
    frame
    && state.overlayState?.overlay_ready !== false
    && frameMatchesSavedMapping(frame, savedAlignment, savedCalibration),
  );
  return {
    frame,
    alignment: applies ? savedAlignment : null,
    calibration: applies ? savedCalibration : null,
    transform: applies ? (savedAlignment?.transform ?? savedCalibration?.transform ?? null) : null,
  };
}

export const useCameraStore = create<CameraStoreState>((set, get) => ({
  devices: [],
  selectedCameraId: null,
  overlayState: null,
  // An overlay should become active only after the user shows one or a camera
  // workflow produces a frame. Starting enabled makes the toolbar look active
  // even when there is nothing available to render.
  overlayVisible: false,
  overlayOpacity: 0.4,
  overlayTone: loadCameraTone(),
  draftOverlayTransform: null,
  draftOverlayBaseTransform: null,
  overlayAdjustMode: false,
  overlayDraftDirty: false,
  calibration: null,
  alignment: null,
  alignmentPreview: null,
  loading: false,
  focusRun: null,
  captureStage: 'idle',
  error: null,
  measuredArea: null,
  measuredAreaField: null,
  measuredAreaLingers: false,

  showMeasuredArea: (alignment) => {
    stopMeasuredAreaTimer();
    set({ ...measuredAreaOf(alignment), measuredAreaLingers: false });
  },

  lingerMeasuredArea: (alignment) => {
    stopMeasuredAreaTimer();
    const shown = measuredAreaOf(alignment);
    set({ ...shown, measuredAreaLingers: shown.measuredArea !== null });
    if (!shown.measuredArea) return;
    measuredAreaTimer = setTimeout(() => {
      measuredAreaTimer = null;
      get().endLingeringMeasuredArea();
    }, MEASURED_AREA_LINGER_MS);
  },

  endLingeringMeasuredArea: () => {
    if (!get().measuredAreaLingers) return;
    stopMeasuredAreaTimer();
    set({ measuredArea: null, measuredAreaField: null, measuredAreaLingers: false });
  },

  refreshDevices: async () => {
    const previousSelectedCameraId = get().selectedCameraId;
    const activeProfileId = useMachineStore.getState().activeProfileId;
    try {
      const devices = await cameraService.listDevices();
      set({ devices, error: null });
      if (useMachineStore.getState().activeProfileId !== null) {
        await get().refreshOverlayState();
        if (
          useMachineStore.getState().activeProfileId === activeProfileId
          && get().selectedCameraId !== previousSelectedCameraId
        ) {
          syncActiveProfileFromBackend();
        }
      }
    } catch (e) {
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  selectCamera: async (cameraId) => {
    const generation = ++selectionGeneration;
    const profileId = useMachineStore.getState().activeProfileId;
    const isCurrent = () => generation === selectionGeneration
      && profileId === useMachineStore.getState().activeProfileId;
    try {
      if (cameraId !== get().selectedCameraId) {
        disposeBrowserCameraSession();
      }
      const selectedCameraId = await cameraService.selectCamera(cameraId);
      if (!isCurrent()) return;
      ++captureRequest;
      set({
        selectedCameraId,
        draftOverlayTransform: null,
        draftOverlayBaseTransform: null,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
        captureStage: 'idle',
        loading: false,
        error: null,
      });
      await get().refreshOverlayState();
      if (!isCurrent()) return;
      await get().refreshCalibration();
      if (!isCurrent()) return;
      await get().refreshAlignment();
      if (!isCurrent()) return;
      syncActiveProfileFromBackend();
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  setNetworkCameraUrl: async (url) => {
    try {
      await cameraService.setNetworkCameraUrl(url, true);
      await get().refreshDevices();
      await get().refreshCalibration();
      await get().refreshAlignment();
      syncActiveProfileFromBackend();
      return true;
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      set({ error: msg });
      notifyError(msg);
      return false;
    }
  },

  syncActiveProfileCamera: async (nextCameraId) => {
    const generation = ++selectionGeneration;
    const profileId = useMachineStore.getState().activeProfileId;
    const isCurrent = () => generation === selectionGeneration
      && profileId === useMachineStore.getState().activeProfileId;
    if (nextCameraId !== undefined && nextCameraId !== get().selectedCameraId) {
      disposeBrowserCameraSession();
    }
    stopMeasuredAreaTimer();
    ++captureRequest;
    set({
      selectedCameraId: nextCameraId !== undefined ? nextCameraId : null,
      overlayState: null,
      calibration: null,
      alignment: null,
      alignmentPreview: null,
      draftOverlayTransform: null,
      draftOverlayBaseTransform: null,
      overlayAdjustMode: false,
      overlayDraftDirty: false,
      measuredArea: null,
      measuredAreaField: null,
      measuredAreaLingers: false,
      captureStage: 'idle',
      loading: false,
      error: null,
    });
    await get().refreshOverlayState();
    if (!isCurrent()) return;
    await Promise.all([
      get().refreshCalibration(),
      get().refreshAlignment(),
    ]);
  },

  refreshOverlayState: async () => {
    const requestedDraft = get().draftOverlayTransform;
    const isCurrent = captureCameraSelection();
    try {
      const state = await cameraService.getAgentState();
      if (!isCurrent()) return;
      set(applyOverlayReply(state, requestedDraft));
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  setOverlayVisible: (overlayVisible) => {
    if (useMachineStore.getState().activeProfileId === null) return;
    const requestedDraft = get().draftOverlayTransform;
    const isCurrent = captureCameraSelection();
    void cameraService.updateOverlayDisplay({ overlayVisible })
      .then((state) => {
        if (!isCurrent()) return;
        set(applyOverlayReply(state, requestedDraft));
      })
      .catch((e) => {
        if (!isCurrent()) return;
        const msg = String(e);
        set({ error: msg });
        notifyError(msg);
      });
  },

  toggleOverlayVisible: () => {
    const overlayVisible = !get().overlayVisible;
    get().setOverlayVisible(overlayVisible);
  },

  setOverlayTone: (tone) => {
    const overlayTone = clampCameraTone({ ...get().overlayTone, ...tone });
    set({ overlayTone });
    saveCameraTone(overlayTone);
  },

  setOverlayOpacity: (opacity) => {
    if (useMachineStore.getState().activeProfileId === null) return;
    const requestedDraft = get().draftOverlayTransform;
    const isCurrent = captureCameraSelection();
    const overlayOpacity = Math.max(0, Math.min(1, opacity));
    void cameraService.updateOverlayDisplay({ overlayOpacity })
      .then((state) => {
        if (!isCurrent()) return;
        set(applyOverlayReply(state, requestedDraft));
      })
      .catch((e) => {
        if (!isCurrent()) return;
        const msg = String(e);
        set({ error: msg });
        notifyError(msg);
      });
  },

  refreshCalibration: async () => {
    const isCurrent = captureCameraSelection();
    try {
      const calibration = await cameraService.getCalibration(get().selectedCameraId);
      if (!isCurrent()) return;
      set({ calibration, error: null });
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  refreshAlignment: async () => {
    const isCurrent = captureCameraSelection();
    try {
      const alignment = await cameraService.getAlignment();
      if (!isCurrent()) return;
      set({ alignment, error: null });
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    }
  },

  captureFrame: async (workspace) => {
    if (get().loading || get().focusRun) return;
    void workspace;
    const ownsCapture = claimCameraCapture();
    const currentSelection = () => {
      const selected = captureCameraSelection();
      return () => ownsCapture() && selected();
    };
    let isCurrent = currentSelection();
    set({ loading: true, captureStage: 'resolving', error: null });
    try {
      const listed = () => get().devices.some((device) => matchesCameraDevice(device, get().selectedCameraId));
      if (get().selectedCameraId && !listed()) {
        // Nothing has looked for cameras yet when the camera panel was never
        // opened, and a camera can be plugged in later. Looking can also
        // replace an old camera ID with the current one, so the selection
        // this capture belongs to is read again afterwards.
        const generation = selectionGeneration;
        const profileId = useMachineStore.getState().activeProfileId;
        await get().refreshDevices();
        if (!ownsCapture() || generation !== selectionGeneration || profileId !== useMachineStore.getState().activeProfileId) return;
        isCurrent = currentSelection();
        if (get().error && !listed()) {
          // The search failed and has already shown why.
          set({ loading: false, captureStage: 'error' });
          return;
        }
      }
      const selectedCameraId = get().selectedCameraId;
      const devices = get().devices;
      const selectedDevice = devices.find((device) => matchesCameraDevice(device, selectedCameraId));
      // Linux already enumerates these devices through V4L2. Capture through
      // the same backend instead of opening a second WebKit/PipeWire portal.
      if (selectedCameraId && selectedDevice?.backend_kind === 'native' && !isLinuxPlatform()) {
        const frame = await captureProfileCameraFrame(selectedDevice, devices, (captureStage) => {
          if (isCurrent()) set({ captureStage });
        });
        if (!isCurrent()) return;
        set({ captureStage: 'saving' });
        await cameraService.saveFrame(
          selectedCameraId,
          frame.imageData,
          frame.widthPx,
          frame.heightPx,
          frame.mediaType,
        );
        if (!isCurrent()) return;
      } else {
        set({ captureStage: 'capturing' });
        // Release the browser's live stream before V4L2 needs the same device.
        if (selectedDevice?.backend_kind === 'native' && isLinuxPlatform()) disposeBrowserCameraSession();
        await cameraService.captureFrame(selectedCameraId);
        if (!isCurrent()) return;
      }
      set({ captureStage: 'saving' });
      const state = await cameraService.getAgentState();
      if (!isCurrent()) return;
      set({ ...applyAgentState(state), loading: false, captureStage: 'success' });
      notifySuccess(i18n.t('notifications.camera.image_captured'));
    } catch (e) {
      if (!isCurrent()) return;
      const msg = e instanceof Error ? e.message : String(e);
      set({ error: msg, loading: false, captureStage: 'error' });
      notifyError(msg);
    } finally {
      // A profile change can invalidate the selection during any await.
      if (ownsCapture() && get().loading) set({ loading: false, captureStage: 'idle' });
    }
  },

  beginOverlayAdjust: (workspace) => {
    const isCurrent = captureCameraSelection();
    const state = get();
    const { frame, transform: savedTransform } = activeSavedMappingForFrame(state);
    if (!frame) return;
    const field = state.overlayState?.centered_bed_mm;
    const fitWorkspace = field ? { bed_width_mm: field[0], bed_height_mm: field[1] } : workspace;
    const draft = state.draftOverlayTransform
      ?? savedTransform
      ?? (fitWorkspace
        ? fitCameraOverlayToWorkspace(frame.width_px, frame.height_px, fitWorkspace)
        : null);
    if (!draft) return;
    set({
      draftOverlayTransform: draft,
      draftOverlayBaseTransform: savedTransform ?? state.draftOverlayBaseTransform ?? draft,
      overlayAdjustMode: true,
      overlayVisible: true,
      overlayDraftDirty: savedTransform ? false : state.overlayDraftDirty,
    });
    void cameraService.updateOverlayDisplay({
      overlayVisible: true,
      overlayAdjustMode: true,
    }).then((agentState) => {
        if (!isCurrent()) return;
      const current = get();
      set({
        ...applyAgentState(agentState),
        draftOverlayTransform: current.draftOverlayTransform,
        draftOverlayBaseTransform: current.draftOverlayBaseTransform,
        overlayAdjustMode: current.overlayAdjustMode,
        overlayDraftDirty: current.overlayDraftDirty,
      });
    }).catch((e) => {
        if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
    });
  },

  exitOverlayAdjust: () => {
    const isCurrent = captureCameraSelection();
    const state = get();
    const { transform: savedTransform } = activeSavedMappingForFrame(state);
    if (savedTransform) {
      set({
        draftOverlayTransform: null,
        draftOverlayBaseTransform: null,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
      });
      void cameraService.updateOverlayDisplay({ overlayAdjustMode: false })
        .then((agentState) => { if (isCurrent()) set(applyAgentState(agentState)); })
        .catch((e) => {
        if (!isCurrent()) return;
          const msg = String(e);
          set({ error: msg });
          notifyError(msg);
        });
      return;
    }
    set({
      draftOverlayTransform: state.draftOverlayBaseTransform,
      overlayAdjustMode: false,
      overlayDraftDirty: false,
    });
    void cameraService.discardOverlayDraft()
      .then((agentState) => { if (isCurrent()) set(applyAgentState(agentState)); })
      .catch((e) => {
        if (!isCurrent()) return;
        const msg = String(e);
        set({ error: msg });
        notifyError(msg);
      });
  },

  fitDraftOverlayToWorkspace: (workspace) => {
    const isCurrent = captureCameraSelection();
    const state = get();
    const { frame, alignment, transform: savedTransform } = activeSavedMappingForFrame(state);
    if (!frame || !workspace) return;
    const field = state.overlayState?.centered_bed_mm ?? alignment?.centered_bed_mm;
    const fitted = fitCameraOverlayToWorkspace(
      alignment?.image_warp?.output_width_px ?? frame.width_px,
      alignment?.image_warp?.output_height_px ?? frame.height_px,
      field ? { bed_width_mm: field[0], bed_height_mm: field[1] } : workspace,
    );
    set({
      draftOverlayTransform: fitted,
      draftOverlayBaseTransform: savedTransform ?? fitted,
      overlayAdjustMode: true,
      overlayDraftDirty: Boolean(savedTransform),
      overlayVisible: true,
    });
    void cameraService.fitOverlayToBed()
      .then((agentState) => { if (isCurrent()) set(applyOverlayReply(agentState, fitted)); })
      .catch((e) => {
        if (!isCurrent()) return;
        const msg = String(e);
        set({ error: msg });
        notifyError(msg);
      });
  },

  setDraftOverlayTransform: (transform, dirty = true) => {
    set({
      draftOverlayTransform: transform,
      overlayDraftDirty: dirty,
      overlayVisible: true,
    });
  },

  commitDraftOverlayTransform: async () => {
    const isCurrent = captureCameraSelection();
    const transform = get().draftOverlayTransform;
    if (!transform) return;
    try {
      const state = await cameraService.commitOverlayTransform(transform);
      if (!isCurrent()) return;
      set(applyOverlayReply(state, transform));
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      throw e;
    }
  },

  saveDraftAlignment: async () => {
    const isCurrent = captureCameraSelection();
    const transform = get().draftOverlayTransform;
    if (!transform) return;
    await get().commitDraftOverlayTransform();
    if (!isCurrent()) return;
    try {
      const state = await cameraService.saveOverlayAlignment();
      if (!isCurrent()) return;
      set(applyAgentState(state));
      syncActiveProfileFromBackend();
      notifySuccess(i18n.t('notifications.camera.alignment_saved'));
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      throw e;
    }
  },

  discardDraftOverlay: () => {
    const isCurrent = captureCameraSelection();
    if (activeSavedMappingForFrame(get()).alignment) return;
    set({
      draftOverlayTransform: null,
      draftOverlayBaseTransform: null,
      overlayAdjustMode: false,
      overlayDraftDirty: false,
    });
    void cameraService.discardOverlayDraft()
      .then((agentState) => { if (isCurrent()) set(applyAgentState(agentState)); })
      .catch((e) => {
        if (!isCurrent()) return;
        const msg = String(e);
        set({ error: msg });
        notifyError(msg);
      });
  },

  solveCalibration: async (cameraId, points) => {
    const result = await cameraService.solveCalibration(cameraId, points);
    set({ error: null });
    notifySuccess(i18n.t('notifications.camera.mapping_solved'));
    return result.calibration;
  },

  saveCalibration: async (cameraId, calibration) => {
    const isCurrent = captureCameraSelection();
    try {
      const saved = await cameraService.saveCalibration(cameraId, calibration);
      if (!isCurrent()) return;
      set({ calibration: saved, error: null });
      await get().refreshOverlayState();
      if (!isCurrent()) return;
      syncActiveProfileFromBackend();
      notifySuccess(i18n.t('notifications.camera.mapping_saved'));
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      throw e;
    }
  },

  resetCalibration: async () => {
    const isCurrent = captureCameraSelection();
    try {
      await cameraService.resetCalibration(get().selectedCameraId);
      if (!isCurrent()) return false;
      set({ calibration: null, error: null });
      await get().refreshOverlayState();
      if (!isCurrent()) return false;
      syncActiveProfileFromBackend();
      notifySuccess(i18n.t('notifications.camera.mapping_reset'));
      return true;
    } catch (e) {
      if (!isCurrent()) return false;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      return false;
    }
  },

  solveAlignment: async (points, physicalBed) => {
    const alignment = await cameraService.solveAlignment(points, get().selectedCameraId, physicalBed);
    set({ error: null });
    notifySuccess(i18n.t('notifications.camera.alignment_solved'));
    return alignment;
  },

  saveAlignment: async (alignment) => {
    const isCurrent = captureCameraSelection();
    try {
      const saved = await cameraService.updateAlignment(alignment, get().selectedCameraId);
      if (!isCurrent()) return;
      set({
        alignment: saved,
        draftOverlayTransform: null,
        draftOverlayBaseTransform: null,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
        error: null,
      });
      await get().refreshOverlayState();
      if (!isCurrent()) return;
      syncActiveProfileFromBackend();
      notifySuccess(i18n.t('notifications.camera.alignment_saved'));
    } catch (e) {
      if (!isCurrent()) return;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      throw e;
    }
  },

  setMaterialThickness: async (thicknessMm) => {
    const isCurrent = captureCameraSelection();
    thicknessRequest += 1;
    const mine = thicknessRequest;
    try {
      const saved = await cameraService.setMaterialThickness(thicknessMm);
      // An older save answering late must not put its value back on screen.
      if (!isCurrent() || mine !== thicknessRequest) return true;
      set({
        alignment: saved,
        draftOverlayTransform: null,
        draftOverlayBaseTransform: null,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
        error: null,
      });
      await get().refreshOverlayState();
      if (isCurrent() && mine === thicknessRequest) {
        syncActiveProfileFromBackend();
      }
      return true;
    } catch (e) {
      if (isCurrent() && mine === thicknessRequest) notifyError(String(e));
      return false;
    }
  },

  adoptSavedAlignment: async (alignment) => {
    const isCurrent = captureCameraSelection();
    set({
      alignment,
      draftOverlayTransform: null,
      draftOverlayBaseTransform: null,
      overlayAdjustMode: false,
      overlayDraftDirty: false,
      error: null,
    });
    await get().refreshOverlayState();
    if (!isCurrent()) return;
    syncActiveProfileFromBackend();
    notifySuccess(i18n.t('notifications.camera.alignment_saved'));
  },

  resetAlignment: async () => {
    const isCurrent = captureCameraSelection();
    try {
      await cameraService.resetAlignment(get().selectedCameraId);
      if (!isCurrent()) return false;
      set({
        alignment: null,
        draftOverlayTransform: null,
        draftOverlayBaseTransform: null,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
        error: null,
      });
      await get().refreshOverlayState();
      if (!isCurrent()) return false;
      syncActiveProfileFromBackend();
      notifySuccess(i18n.t('notifications.camera.alignment_reset'));
      return true;
    } catch (e) {
      if (!isCurrent()) return false;
      const msg = String(e);
      set({ error: msg });
      notifyError(msg);
      return false;
    }
  },
}));
