import { waitForWorkspacePaint } from './utils/workspaceFrame';
import { finish as finishDriverCheck, useFirstUse } from './services/firstUse';
import { isUserCancel } from './utils/userCancel';
import { useArtLibraryStore } from './stores/artLibraryStore';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { AppShell } from './components/layout/AppShell';
import { ToastContainer } from './components/shared/ToastContainer';
import type { ControllerSetup } from './types/onboarding';
import { testCenter } from './components/dialogs/virtual/entry';
import { DeviceSettingsDialog } from './components/dialogs/DeviceSettingsDialog';
import { OnboardingHost } from './components/dialogs/LaserOnboardingDialog';
import { OnboardingNewsNotice } from './components/dialogs/onboarding/OnboardingNewsNotice';
import { RecoveryDialog } from './components/settings/RecoveryDialog';
import { ArtworkBoundsDialog } from './components/dialogs/ArtworkBoundsDialog';
import { PreviewWindow } from './components/dialogs/PreviewWindow';
import { ContinueJobPreviewBridge } from './components/dialogs/ContinueJobPreviewBridge';
import { AboutDialog } from './components/settings/AboutDialog';
import { UpdateDialog } from './components/settings/UpdateDialog';
import { WelcomeDialog } from './components/welcome/WelcomeDialog';
import { SettingsDialog } from './components/settings/SettingsDialog';
import { HotkeyEditorDialog } from './components/settings/HotkeyEditorDialog';
import { TraceImageDialog } from './components/dialogs/TraceImageDialog';
import { AdjustImageDialog } from './components/dialogs/AdjustImageDialog';
import { BooleanAssistantDialog } from './components/dialogs/BooleanAssistantDialog';
import { TextPersonalizationDialog } from './components/dialogs/TextPersonalizationDialog';
import { CopyAlongPathDialog } from './components/dialogs/CopyAlongPathDialog';
import { BarcodeDialog } from './components/dialogs/BarcodeDialog';
import { CloseSelectedPathsWithToleranceDialog } from './components/dialogs/CloseSelectedPathsWithToleranceDialog';
import { DockDialog } from './components/dialogs/DockDialog';
import { DeleteDuplicatesDialog } from './components/dialogs/DeleteDuplicatesDialog';
import { UnsavedChangesDialog } from './components/dialogs/UnsavedChangesDialog';
import { PdfPagePickerDialog } from './components/import/PdfPagePickerDialog';
import { NestDialog } from './components/dialogs/NestDialog';
import { MaterialTestDialog } from './components/dialogs/MaterialTestDialog';
import { FocusTestDialog } from './components/dialogs/FocusTestDialog';
import { IntervalTestDialog } from './components/dialogs/IntervalTestDialog';
import { PrintAndCutDialog } from './components/dialogs/PrintAndCutDialog';
import { PinPointPositioningDialog } from './components/dialogs/PinPointPositioningDialog';
import { PrintDialog } from './components/dialogs/PrintDialog';
import { FeedbackErrorBoundary } from './components/dialogs/FeedbackErrorBoundary';
import { FeedbackReportDialog } from './components/dialogs/FeedbackReportDialog';
import { useAppStore } from './stores/appStore';
import { usePrintAndCutStore } from './stores/printAndCutStore';
import type { PrintAndCutStateSnapshot } from './services/printAndCutService';
import { useProjectStore } from './stores/projectStore';
import { usePreviewStore } from './stores/previewStore';
import { useUiStore } from './stores/uiStore';
import { useConnectedLibraryEvents, useConnectedLibraryStore, usePrintcutcarveLibraryStore } from './stores/connectedLibraryStore';
import { useUndoStore } from './stores/undoStore';
import { useUnsavedGuardStore } from './stores/unsavedGuardStore';
import i18n, { ensureLocaleLoaded } from './i18n';
import { useMachineStore } from './stores/machineStore';
import { useFootPedalStore } from './stores/footPedalStore';
import { useJobRecoveryStore } from './stores/jobRecoveryStore';
import { reportedPosition } from './utils/workspaceCoordinates';
import { bumpJobLifecycleGeneration, consumeSuppressedProfileEvent } from './stores/machineStore';
import {
  captureBslFocusFrame,
  captureProfileCameraFrame,
  claimCameraCapture,
  matchesCameraDevice,
  useCameraStore,
} from './stores/cameraStore';
import { useUpdateStore } from './stores/updateStore';
import { useWelcomeStore, shouldShowWelcome, hasActivePaidConnection } from './stores/welcomeStore';
import { useMacroStore } from './stores/macroStore';
import { useNotificationStore } from './stores/notificationStore';
import { localizeBackendMessage, localizeImportWarning, wrapBackendError } from './i18n/errors';
import { handleWorkspaceRequest, trackWorkspaceRefresh } from './commands/agentWorkspace';
import { useEventListener } from './hooks/useEventListener';
import { useAutosave } from './hooks/useAutosave';
import { useMachinePolling } from './hooks/useMachinePolling';
import { useBslWorkLightSync } from './hooks/useBslWorkLightSync';
import { useLiveFraming } from './hooks/useLiveFraming';
import { useRemoteHostPolling } from './hooks/useRemoteHostPolling';
import { persistenceService } from './services/persistenceService';
import { showAdditionalLaserWindowNoticeOnce } from './services/laserWindowNotice';
import { reportSettingsSaveFailure } from './services/settingsSaveFailure';
import { cameraService } from './services/cameraService';
import { exportCanvasScreenshot } from './services/canvasScreenshotExportService';
import { getCanvasViewportSize } from './canvas/canvasViewportRegistry';
import { zoomToFitBounds } from './canvas/ViewportTransform';
import {
  effectiveTransformLocks,
  isTransformLocked,
  notifyTransformLocked,
} from './utils/transformLocks';
import { matchesHotkey } from './utils/hotkeyMatch';
import { partDoneText } from './utils/partText';
import { formatClock } from './utils/batchTime';
import { playJobCompletedSound, playJobFailedSound } from './utils/jobSound';
import { matchesRepeat, sessionJobOptions, type SessionJobOptions } from './types/jobOptions';
import { useAutoStartStore } from './stores/autoStartStore';
import { shouldCanvasHandleTab } from './utils/canvasTabKey';
import { createSelectionContext, isBooleanCompatible } from './commands/selectionContext';
import {
  BOOLEAN_ASSISTANT_OPEN_EVENT,
  executeAppCommand,
  getAppCommandState,
  isNativeMenuOwnedShortcut,
  QUICK_HELP_DOCS_URL,
  setAppCommandDialogActions,
  type AppCommandDialogActions,
} from './commands/appCommands';
import { APP_COMMANDS } from './commands/appCommandIds';
import { defaultHotkeyIsOverriddenByEvent, findCommandForKeyboardEvent, zoomCommandForPlainKey } from './commands/commandRegistry';
import { appService } from './services/appService';
import { feedbackService } from './services/feedbackService';
import { machineService } from './services/machineService';
import type { ColumnSplitRatios, DockSide, PhysicalDockZone } from './panels';
import {
  COLUMN_ZONES,
  createDefaultLayout,
  DEFAULT_LEFT_PANEL_WIDTH,
  normalizeToolbarVisibility,
  getPanelById,
  getRunSizeFromShared,
  PANEL_LAYOUT_VERSION,
} from './panels';
import { discardRecoveryBatch } from './utils/recovery';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from './utils/lengthUnits';
import {
  clearClipboard,
  hasClipboardData,
  clipboardCut,
  clipboardCopy,
  clipboardPaste,
  clipboardPasteInPlace,
  clipboardDuplicate,
} from './utils/clipboard';
import { pasteClipboardArtworkFromEvent } from './utils/systemClipboard';
import { isEditableEventTarget } from './utils/editableTarget';
import type { RecoveryInfo } from './services/persistenceService';
import type { AppEvent } from './types/events';
import type { AppSettings } from './types/commands';
import type { CameraDeviceInfo } from './types/camera';
import { useActiveMachineIsGalvo } from './utils/galvoUi';
import { isNativeMenuActive } from './utils/platform';
import { FEEDBACK_REPORT_OPEN_EVENT, type FeedbackReportOpenDetail } from './feedbackEvents';
import type { JobProgress } from './types/machine';
import {
  postJobPromptFingerprint,
  recordPostJobPromptOutcome,
  shouldOfferPostJobCompatibility,
  shouldShowPostJobPrompt,
} from './utils/postJobCompatibilityPrompt';
import { projectWindowTitle } from './utils/windowTitle';

const EMPTY_LAYERS: import('./types/project').Layer[] = [];
const EMPTY_RECENT_FILES: import('./types/commands').RecentFile[] = [];
const JOB_PROGRESS_EVENT_TYPES = new Set([
  'job.started',
  'job.progress',
  'job.paused',
  'job.resumed',
  'job.completed',
  'job.failed',
  'job.cancelled',
]);
// The stopped-job card reads the saved job set again after any of these.
const RECOVERY_REFRESH_EVENT_TYPES = new Set([
  'job.completed',
  'job.failed',
  'job.cancelled',
  'job.tick_failed',
  // Stop keeps the saved job and, while the laser stays connected, sends
  // only this event.
  'machine.emergency_stop',
  'machine.connected',
  'machine.disconnected',
]);
const TERMINAL_JOB_STATES = new Set<JobProgress['state']>(['completed', 'failed', 'cancelled']);

interface CameraCaptureRequestedPayload {
  request_id?: string;
  camera_id?: string;
}

interface CameraOverlayRenderRequestedPayload {
  request_id?: string;
  options?: {
    output_path?: string;
    frame_id?: string | null;
    view?: 'fit' | 'current';
    format?: string;
  };
}

interface CameraFrameDimensionMismatchPayload {
  profile_id?: string;
  camera_id?: string | null;
  frame_width_px?: number;
  frame_height_px?: number;
  expected_width_px?: number;
  expected_height_px?: number;
}

function isExportCancelledError(error: unknown): boolean {
  return isUserCancel(error);
}

function persistPostJobPromptOutcome(
  fingerprint: string,
  outcome: 'offered' | 'completed',
): boolean {
  try {
    return recordPostJobPromptOutcome(fingerprint, outcome, window.localStorage);
  } catch {
    // Storage may be disabled; this preference is non-essential.
    return false;
  }
}

function isProductionPayload(
  payload: unknown,
): payload is { enabled: boolean; parts_done: number; parts_wanted: number; laser_ms?: number } {
  if (typeof payload !== 'object' || payload === null) return false;
  const value = payload as Record<string, unknown>;
  return typeof value.enabled === 'boolean'
    && typeof value.parts_done === 'number'
    && typeof value.parts_wanted === 'number';
}

function isJobProgressPayload(payload: unknown): payload is JobProgress {
  return !!payload
    && typeof payload === 'object'
    && typeof (payload as { state?: unknown }).state === 'string';
}

function isTerminalJobProgress(progress: JobProgress | null): progress is JobProgress {
  return !!progress && TERMINAL_JOB_STATES.has(progress.state);
}

// Set only by the host launcher. Permission checks always run in Rust.
const backgroundWorkspace = (window as Window & { __BEAMBENCH_BACKGROUND__?: boolean })
  .__BEAMBENCH_BACKGROUND__ === true;

async function runShortcutAsync(action: () => Promise<unknown>) {
  try {
    await action();
  } catch (error) {
    if (isExportCancelledError(error)) {
      return;
    }
    useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
  }
}

/** Keys Node Edit handles itself. The app must not also apply them to the whole object. */
const NODE_EDIT_KEYS = new Set([
  'Escape', 'Delete', 'Backspace', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight',
]);

function isJogLaserBrowserNavigationShortcut(event: KeyboardEvent): boolean {
  const ctrl = event.ctrlKey || event.metaKey;
  if (!ctrl) return false;
  const bracket = event.key === '[' || event.key === ']';
  if (event.altKey) return bracket && !event.shiftKey;
  // With Shift, many keyboards report the brackets as braces.
  return event.shiftKey && (bracket || event.key === '{' || event.key === '}');
}

function PreviewWindowBridge() {
  const previewWindowOpen = usePreviewStore((s) => s.previewWindowOpen);
  const previewData = usePreviewStore((s) => s.data);
  const previewState = usePreviewStore((s) => s.state);
  const manualRefreshRequired = usePreviewStore((s) => s.manualRefreshRequired);
  const previewGenerationDialogVisible = usePreviewStore((s) => s.previewGenerationDialogVisible);
  const refreshPreview = usePreviewStore((s) => s.refreshPreview);
  const cancelPreviewGeneration = usePreviewStore((s) => s.cancelPreviewGeneration);
  const closePreviewWindow = usePreviewStore((s) => s.closePreviewWindow);
  const layers = useProjectStore((s) => s.project?.layers) ?? EMPTY_LAYERS;
  const workspace = useProjectStore((s) => s.project?.workspace) ?? null;

  if (!previewWindowOpen) return null;

  return (
    <PreviewWindow
      data={previewData}
      previewState={previewState}
      manualRefreshRequired={manualRefreshRequired}
      previewGenerationDialogVisible={previewGenerationDialogVisible}
      layers={layers}
      workspace={workspace}
      onRefresh={() => { void refreshPreview(); }}
      onCancelGeneration={() => { void cancelPreviewGeneration(); }}
      onClose={closePreviewWindow}
    />
  );
}

interface NativeMenuCommandPayload {
  commandId: string;
  filePath?: string;
}

export function NativeMenuBridge({ dialogActions }: { dialogActions: AppCommandDialogActions }) {
  const galvo = useActiveMachineIsGalvo();
  const hasLaserPosition = useMachineStore((s) => reportedPosition(s, 'machine_position') !== null);
  const project = useProjectStore((s) => s.project);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const canUndo = useUndoStore((s) => s.canUndo);
  const canRedo = useUndoStore((s) => s.canRedo);
  const hasClipboard = useUiStore((s) => s.hasClipboard);
  const sidePanelsVisible = useUiStore((s) => s.sidePanelsVisible);
  const artworkDisplayMode = useUiStore((s) => s.artworkDisplayMode);
  const smoothEdges = useUiStore((s) => s.smoothEdges);
  const panelLayout = useUiStore((s) => s.panelLayout);
  const workspaceMode = useUiStore((s) => s.workspaceMode);
  const hiddenPanelIds = workspaceMode === 'run'
    ? panelLayout.runHiddenPanelIds
    : panelLayout.hiddenPanelIds;
  const toolbarVisibility = panelLayout.toolbarVisibility;
  const textEditObjectId = useUiStore((s) => s.textEditObjectId);
  const showPreview = usePreviewStore((s) => s.showPreview);
  const previewWindowOpen = usePreviewStore((s) => s.previewWindowOpen);
  const previewState = usePreviewStore((s) => s.state);
  const recentFiles = useAppStore((s) => s.settings?.recent_files);
  const customHotkeys = useAppStore((s) => s.settings?.custom_hotkeys);
  const displayLanguage = useAppStore((s) => s.settings?.display_language);

  // Tell the backend the webview actually booted. The backend's startup
  // watchdog shows a native "could not start" dialog if this never arrives
  // (old system WebKit that cannot run the bundled JS), and the Quit menu
  // falls back to a native exit until it does.
  useEffect(() => {
    if (backgroundWorkspace) return;
    invoke('mark_frontend_ready').catch(() => {
      // Non-fatal: only the watchdog depends on it.
    });
  }, []);

  // A job that stopped in an earlier run may still be continuable.
  useEffect(() => {
    void useJobRecoveryStore.getState().refresh();
  }, []);

  // Apply persisted display_language to i18next when settings hydrate or
  // change. Never skip solely because i18n.language already matches once a
  // switch has started: an earlier lazy-loaded locale import could still be in
  // flight and otherwise finish last, leaving the app in the stale language.
  const languageRequestIdRef = useRef(0);
  useEffect(() => {
    if (!displayLanguage) return;
    if (languageRequestIdRef.current === 0 && i18n.language === displayLanguage) return;
    const requestId = ++languageRequestIdRef.current;
    const target = displayLanguage;
    void (async () => {
      try {
        await ensureLocaleLoaded(target);
        if (languageRequestIdRef.current !== requestId) return;
        await i18n.changeLanguage(target);
      } catch (error) {
        if (languageRequestIdRef.current === requestId) {
          console.error('[Beam Bench] Failed to change display language', error);
        }
      }
    })();
  }, [displayLanguage]);

  // When language changes, rebuild the native menu so section/submenu
  // titles relabel. The update_native_menu_state effect below keeps the
  // language check item state in sync, but it cannot update top-level
  // submenu titles (File, Edit, …) — those require a menu rebuild.
  //
  // Race-safety: ensure the target bundle is loaded, cancel stale in-flight
  // rebuilds when displayLanguage changes again, and use `getFixedT` so the
  // menu always renders the requested locale.
  useEffect(() => {
    if (!isNativeMenuActive()) return;
    if (!displayLanguage) return;
    let cancelled = false;
    void (async () => {
      const { buildNativeMenuLabels } = await import('./services/nativeMenuLabels');
      await ensureLocaleLoaded(displayLanguage);
      if (cancelled) return;
      const fixedT = i18n.getFixedT(displayLanguage);
      const labels = buildNativeMenuLabels(fixedT);
      if (cancelled) return;
      try {
        await invoke('rebuild_native_menu', {
          labels,
          state: getAppCommandState(),
        });
      } catch (error) {
        if (!cancelled) {
          console.error('[Beam Bench] Failed to rebuild native menu for locale', error);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [displayLanguage]);
  const objectStateKey = useMemo(
    () => project?.objects
      .map((object) => `${object.id}:${object.locked ? '1' : '0'}:${object.data.type}`)
      .join('|') ?? '',
    [project?.objects],
  );
  const recentFilesKey = useMemo(
    () => (recentFiles ?? EMPTY_RECENT_FILES).map((file) => `${file.path}:${file.name}`).join('|'),
    [recentFiles],
  );
  const customHotkeysKey = useMemo(
    () => JSON.stringify(customHotkeys ?? {}),
    [customHotkeys],
  );
  const hiddenPanelIdsKey = useMemo(
    () => hiddenPanelIds.join('|'),
    [hiddenPanelIds],
  );
  const toolbarVisibilityKey = useMemo(
    () => JSON.stringify(toolbarVisibility),
    [toolbarVisibility],
  );

  useEffect(() => {
    if (!isNativeMenuActive()) return undefined;

    let unlisten: UnlistenFn | undefined;
    let cancelled = false;
    listen<NativeMenuCommandPayload>('native-menu-command', (event) => {
      if (testCenter) {
        if (testCenter.isOpen()) return;
        if (event.payload.commandId === testCenter.commandId) return testCenter.open();
      }
      void executeAppCommand(event.payload.commandId, dialogActions, {
        filePath: event.payload.filePath,
        source: 'native-menu',
      });
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    }).catch((error) => {
      console.error('[Beam Bench] Failed to subscribe to native menu events', error);
      useNotificationStore.getState().push(i18n.t('notifications.menu_subscribe_failed'), 'warning');
    });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [dialogActions]);

  useEffect(() => {
    if (!isNativeMenuActive()) return;
    void invoke('update_native_menu_state', { state: getAppCommandState() }).catch((error) => {
      console.error('[Beam Bench] Failed to update native menu state', error);
    });
  }, [
    canRedo,
    canUndo,
    hasLaserPosition,
    galvo,
    customHotkeysKey,
    hasClipboard,
    hiddenPanelIdsKey,
    objectStateKey,
    previewState,
    previewWindowOpen,
    project,
    recentFilesKey,
    selectedObjectIds,
    showPreview,
    sidePanelsVisible,
    textEditObjectId,
    toolbarVisibilityKey,
    workspaceMode,
    artworkDisplayMode,
    smoothEdges,
    displayLanguage,
  ]);

  return null;
}

function AgentSelectionSyncBridge() {
  const projectId = useProjectStore((s) => s.project?.metadata.project_id ?? null);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const selectedLayerId = useProjectStore((s) => s.selectedLayerId);
  const selectionKey = useMemo(
    () => selectedObjectIds.join('|'),
    [selectedObjectIds],
  );

  useEffect(() => {
    const timer = window.setTimeout(() => {
      const frontendUpdatedAtMs = performance.timeOrigin + performance.now();
      void invoke('agent_sync_selection', {
        selectedObjectIds,
        selectedLayerId,
        projectId,
        frontendUpdatedAtMs,
      }).catch((error) => {
        console.error('[Beam Bench] Failed to sync agent selection state', error);
      });
    }, 75);

    return () => window.clearTimeout(timer);
  }, [projectId, selectedLayerId, selectedObjectIds, selectionKey]);

  return null;
}

function WindowTitleBridge() {
  const projectPath = useProjectStore((s) => s.projectPath);
  const projectName = useProjectStore((s) => s.project?.metadata.project_name ?? null);
  const dirty = useProjectStore((s) => s.project?.dirty ?? false);

  const port = useMachineStore((s) => s.connectionPreview ? null : s.connectedPort);
  const profileName = useMachineStore((s) =>
    s.connectedPort && s.activeProfileId
      ? s.profiles.find((profile) => profile.id === s.activeProfileId)?.name
      : null,
  );

  useEffect(() => {
    const title = projectWindowTitle(projectPath, projectName, dirty, port, profileName);
    document.title = title;
    void appService.setWindowTitle(title).catch((error) => {
      console.error('[Beam Bench] Failed to update the native window title', error);
    });
  }, [dirty, port, profileName, projectName, projectPath]);

  return null;
}

function PreviewGenerationDialog() {
  const visible = usePreviewStore((s) => s.previewGenerationDialogVisible);
  const title = usePreviewStore((s) => s.previewGenerationDialogTitle);
  const cancelPreviewGeneration = usePreviewStore((s) => s.cancelPreviewGeneration);

  useEffect(() => {
    if (!visible) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        void cancelPreviewGeneration();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [visible, cancelPreviewGeneration]);

  if (!visible) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="preview-generation-title"
      className="fixed inset-0 z-[9500] flex items-center justify-center bg-black/20"
    >
      <div className="w-[360px] max-w-[90vw] rounded-xl border border-bb-border bg-bb-panel shadow-2xl">
        <div className="px-6 py-5 flex flex-col gap-4">
          <h2 id="preview-generation-title" className="text-sm font-semibold text-bb-text text-center">
            {title}
          </h2>
          <div
            className="h-2 overflow-hidden rounded-full bg-bb-border"
            aria-label={i18n.t('status.preview_in_progress')}
          >
            <div className="h-full w-1/3 rounded-full bg-bb-accent animate-pulse" />
          </div>
          <div className="flex justify-center">
            <button
              type="button"
              onClick={() => { void cancelPreviewGeneration(); }}
              className="px-4 py-1.5 rounded-md bg-bb-accent text-bb-on-accent text-sm font-medium hover:brightness-110 focus:outline-none focus:ring-2 focus:ring-bb-accent"
            >
              {i18n.t('common.cancel')}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

function NestingOverlay() {
  const visible = useUiStore((s) => s.nestingInProgress);
  if (!visible) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="nesting-overlay-title"
      className="fixed inset-0 z-[9500] flex items-center justify-center bg-black/20"
    >
      <div className="w-[360px] max-w-[90vw] rounded-xl border border-bb-border bg-bb-panel shadow-2xl">
        <div className="px-6 py-5 flex flex-col gap-4">
          <h2 id="nesting-overlay-title" className="text-sm font-semibold text-bb-text text-center">
            {i18n.t('status.nesting_in_progress')}
          </h2>
          <div className="h-2 overflow-hidden rounded-full bg-bb-border" aria-label={i18n.t('status.nesting_in_progress')}>
            <div className="h-full w-1/3 rounded-full bg-bb-accent animate-pulse" />
          </div>
        </div>
      </div>
    </div>
  );
}

function App() {
  const connectedLibrariesReady = useConnectedLibraryEvents();
  const craftgineerPaidThrough = useConnectedLibraryStore((s) => s.status?.paidThrough);
  const printcutcarvePaidThrough = usePrintcutcarveLibraryStore((s) => s.status?.paidThrough);
  const paidConnection = hasActivePaidConnection(craftgineerPaidThrough, printcutcarvePaidThrough);
  const [startupPromoRequested, setStartupPromoRequested] = useState(false);
  useEffect(() => {
    if (paidConnection) useWelcomeStore.getState().closeDialog();
    if (!startupPromoRequested || !connectedLibrariesReady) return;
    setStartupPromoRequested(false);
    if (!paidConnection) useWelcomeStore.getState().openDialog();
  }, [startupPromoRequested, connectedLibrariesReady, paidConnection]);
  const fetchStatus = useAppStore((s) => s.fetchStatus);
  const fetchSettings = useAppStore((s) => s.fetchSettings);
  const loadProject = useProjectStore((s) => s.loadProject);
  const restoreRecoveredProject = useProjectStore((s) => s.restoreRecoveredProject);
  const loadProfiles = useMachineStore((s) => s.loadProfiles);
  const hydrateSession = useMachineStore((s) => s.hydrateSession);
  const updateDialogOpen = useUpdateStore((s) => s.dialogOpen);
  const runStartupUpdateCheck = useUpdateStore((s) => s.runStartupCheck);
  const welcomeDialogOpen = useWelcomeStore((s) => s.dialogOpen);
  const projectBootstrapStartedRef = useRef(false);
  const [layoutReady, setLayoutReady] = useState(false);

  const [recoveries, setRecoveries] = useState<RecoveryInfo[]>([]);
  // dismissing the recovery dialog (X / backdrop) should hide it for
  // this session without discarding the underlying recovery files. A separate
  // dismiss flag lets recoveries stay in state so they can re-surface (e.g.
  // on re-mount or next startup) without being purged like Discard All.
  const [recoveryDismissed, setRecoveryDismissed] = useState(false);
  const [duplicateReview, setDuplicateReview] = useState<{ count: number; apply: () => Promise<void> } | null>(null);
  const [agentDock, setAgentDock] = useState<string[] | null>(null);
  const [agentSetup, setAgentSetup] = useState(false);
  const [noticeSetup, setNoticeSetup] = useState<ControllerSetup>();
  const [showAboutDialog, setShowAboutDialog] = useState(false);
  const [showSettingsDialog, setShowSettingsDialog] = useState(false);
  const [showHotkeyEditorDialog, setShowHotkeyEditorDialog] = useState(false);
  const [traceDialogObjectId, setTraceDialogObjectId] = useState<string | null>(null);
  const [adjustDialogObjectId, setAdjustDialogObjectId] = useState<string | null>(null);
  const [booleanAssistantObjectIds, setBooleanAssistantObjectIds] = useState<string[] | null>(null);
  const [copyAlongPathDialogState, setCopyAlongPathDialogState] = useState<{
    objectIds: string[];
    pathObjectId: string;
  } | null>(null);
  const [personalizeTextObjectId, setPersonalizeTextObjectId] = useState<string | null>(null);
  const [barcodeDialog, setBarcodeDialog] = useState<{ layerId: string; objectId?: string } | null>(null);
  const [nestDialogObjectIds, setNestDialogObjectIds] = useState<string[] | null>(null);
  const [closeToleranceObjectIds, setCloseToleranceObjectIds] = useState<string[] | null>(null);
  const [deleteDuplicatesCount, setDeleteDuplicatesCount] = useState<number | null>(null);
  const [feedbackDialog, setFeedbackDialog] = useState<FeedbackReportOpenDetail | null>(null);
  const startupCrashPromptChecked = useRef(false);
  const [showMaterialTestDialog, setShowMaterialTestDialog] = useState(false);
  const [showPrintDialog, setShowPrintDialog] = useState(false);
  const [showFocusTestDialog, setShowFocusTestDialog] = useState(false);
  const [showIntervalTestDialog, setShowIntervalTestDialog] = useState(false);
  const [showPrintAndCutDialog, setShowPrintAndCutDialog] = useState(false);
  const [showPinPointDialog, setShowPinPointDialog] = useState(false);
  const deleteDuplicatesResolveRef = useRef<((confirmed: boolean) => void) | null>(null);

  useAutosave();
  useMachinePolling();
  useBslWorkLightSync();
  useLiveFraming();
  useRemoteHostPolling();

  useEffect(() => {
    void cameraService.registerAgentBridge().catch((error) => {
      console.error('[Beam Bench] Failed to register camera agent bridge', error);
    });
    return () => {
      void cameraService.unregisterAgentBridge().catch((error) => {
        console.error('[Beam Bench] Failed to unregister camera agent bridge', error);
      });
    };
  }, []);

  const resolveDeleteDuplicatesDialog = useCallback((confirmed: boolean) => {
    const resolve = deleteDuplicatesResolveRef.current;
    deleteDuplicatesResolveRef.current = null;
    setDeleteDuplicatesCount(null);
    resolve?.(confirmed);
  }, []);

  const confirmDeleteDuplicates = useCallback(async (objectIds: string[]): Promise<boolean> => {
    const duplicateCount = await useProjectStore.getState().countDuplicates(objectIds);
    deleteDuplicatesResolveRef.current?.(false);
    return new Promise<boolean>((resolve) => {
      deleteDuplicatesResolveRef.current = resolve;
      setDeleteDuplicatesCount(duplicateCount);
    });
  }, []);

  useEffect(() => () => {
    deleteDuplicatesResolveRef.current?.(false);
    deleteDuplicatesResolveRef.current = null;
  }, []);

  const nativeMenuDialogActions = useMemo<AppCommandDialogActions>(() => ({
    // Let the first CLI call return while the user or agent reviews the count.
    openDuplicateReview: async ids => {
      const store = useProjectStore.getState();
      const count = await store.countDuplicates(ids);
      setDuplicateReview({ count, apply: async () => {
        setDuplicateReview(null);
        if (useProjectStore.getState().project === store.project) await store.deleteDuplicates(ids);
      } });
    },
    openDock: setAgentDock,
    openDeviceSettings: () => setAgentSetup(true),
    openAbout: () => setShowAboutDialog(true),
    openSettings: () => setShowSettingsDialog(true),
    openPrint: () => setShowPrintDialog(true),
    openHotkeyEditor: () => setShowHotkeyEditorDialog(true),
    openTraceImage: (objectId: string) => setTraceDialogObjectId(objectId),
    openAdjustImage: (objectId: string) => setAdjustDialogObjectId(objectId),
    openOffset: (objectIds: string[]) => useUiStore.getState().openModifierProperties('offset', objectIds),
    openGridArray: (objectIds: string[]) => useUiStore.getState().openModifierProperties('grid_array', objectIds),
    openCircularArray: (objectIds: string[]) => useUiStore.getState().openModifierProperties('circular_array', objectIds),
    openCopyAlongPath: (objectIds, pathObjectId) => setCopyAlongPathDialogState({ objectIds: [...objectIds], pathObjectId }),
    openBooleanAssistant: (objectIds: string[]) => setBooleanAssistantObjectIds([...objectIds]),
    openPersonalizeText: setPersonalizeTextObjectId,
    openBarcode: (layerId: string, objectId?: string) => setBarcodeDialog({ layerId, objectId }),
    openNest: (objectIds: string[]) => setNestDialogObjectIds([...objectIds]),
    openCloseSelectedPathsWithTolerance: (objectIds: string[]) => setCloseToleranceObjectIds(objectIds),
    confirmDeleteDuplicates,
    openMaterialTest: () => setShowMaterialTestDialog(true),
    openFocusTest: () => setShowFocusTestDialog(true),
    openIntervalTest: () => setShowIntervalTestDialog(true),
    openPrintAndCut: () => setShowPrintAndCutDialog(true),
    openPinPointPositioning: () => setShowPinPointDialog(true),
    openReportBug: () => setFeedbackDialog({
      kind: 'bug',
      title: '',
      description: '',
      sourceContext: { source: 'help_menu', correlation_ts: new Date().toISOString() },
    }),
  }), [
    confirmDeleteDuplicates,
  ]);

  useEffect(
    () => setAppCommandDialogActions(nativeMenuDialogActions),
    [nativeMenuDialogActions],
  );

  useEffect(() => {
    const openFeedback = (event: Event) => {
      const detail = (event as CustomEvent<FeedbackReportOpenDetail>).detail;
      setFeedbackDialog(detail);
    };
    window.addEventListener(FEEDBACK_REPORT_OPEN_EVENT, openFeedback);
    return () => window.removeEventListener(FEEDBACK_REPORT_OPEN_EVENT, openFeedback);
  }, []);

  useEffect(() => {
    if (backgroundWorkspace || startupCrashPromptChecked.current) return;
    startupCrashPromptChecked.current = true;

    const correlationTs = new Date().toISOString();
    const title = i18n.t('feedback.previous_crash_title');
    const description = i18n.t('feedback.previous_crash_description');
    const sourceContext = {
      source: 'startup_crash_check',
      feature: 'startup',
      correlation_ts: correlationTs,
    };

    void feedbackService.previewReport({
      kind: 'crash',
      title,
      description,
      notes: null,
      reply_to_email: null,
      include_project_file: false,
      source_context: sourceContext,
    }).then((bundle) => {
      if ((bundle?.recent_panics?.length ?? 0) === 0) return;
      setFeedbackDialog((current) => current ?? {
        kind: 'crash',
        title,
        description,
        sourceContext,
      });
    }).catch(() => {
      // Startup crash prompting is best-effort; manual Help > Report a Bug remains available.
    });
  }, []);

  useEffect(() => {
    const openBooleanAssistant = (event: Event) => {
      const objectIds = (event as CustomEvent<string[]>).detail;
      if (Array.isArray(objectIds) && objectIds.length >= 2) {
        setBooleanAssistantObjectIds([...objectIds]);
      }
    };

    window.addEventListener(BOOLEAN_ASSISTANT_OPEN_EVENT, openBooleanAssistant);
    return () => window.removeEventListener(BOOLEAN_ASSISTANT_OPEN_EVENT, openBooleanAssistant);
  }, []);

  // Clear clipboard when project changes (new/open/close/restore)
  useEffect(() => {
    let prevProjectId: string | undefined;
    const unsubscribe = useProjectStore.subscribe((state) => {
      const curId = state.project?.metadata.project_id;
      if (curId !== prevProjectId) {
        if (prevProjectId !== undefined) {
          clearClipboard();
        }
        prevProjectId = curId;
      }
    });
    return unsubscribe;
  }, []);

  useEffect(() => {
    fetchStatus();
    fetchSettings();
    // Restore panel layout from persisted settings
    appService.getSettings().then((settings) => {
      const ui = useUiStore.getState();
      ui.setGridSpacing(settings.grid_spacing_mm);
      ui.setNudgeSteps({
        normal: settings.nudge_step_mm,
        fine: settings.nudge_step_fine_mm,
        coarse: settings.nudge_step_coarse_mm,
      });
      if (settings.panel_layout) {
        const pl = settings.panel_layout;
        if (
          !pl.zones
          || !Array.isArray(pl.hidden_panel_ids)
          || !Array.isArray(pl.floating_panels)
          || typeof pl.upper_split_ratio !== 'number'
          || typeof pl.right_panel_width !== 'number'
        ) {
          throw new Error('Invalid persisted panel layout');
        }
        const defaults = createDefaultLayout();
        // Drop panels that no longer exist (e.g. retired color_palette)
        // from persisted layouts.
        const knownPanel = (id: string) => getPanelById(id) !== undefined;
        const restoreFloatingPanels = (panels: NonNullable<typeof pl.floating_panels>) =>
          panels.filter((fp) => knownPanel(fp.panel_id)).map((fp) => ({
            panelId: fp.panel_id,
            // Clamp restored positions so the title bar is always reachable
            // (saved on a larger window, or stranded by an old bug).
            x: Math.max(0, Math.min(window.innerWidth - 100, fp.x)),
            y: Math.max(0, Math.min(window.innerHeight - 40, fp.y)),
            width: fp.width,
            height: fp.height,
            zIndex: fp.z_index,
            originZone: fp.origin_zone ?? undefined,
            originIndex: fp.origin_index ?? undefined,
          }));
        const restoreZones = (
          persisted: Record<string, { panel_ids: string[]; active_tab: string }> | undefined,
          fallback: typeof defaults.zones,
        ) => {
          const migrated: Record<string, { panel_ids: string[]; active_tab: string }> | undefined = persisted ? {
            ...persisted,
            'top-right': persisted['top-right'] ?? persisted['upper-right'],
            'middle-right': persisted['middle-right'] ?? persisted['lower-right'],
            'top-left': persisted['top-left'] ?? persisted.left,
            'bottom-right': persisted['bottom-right'] ?? persisted.bottom,
          } : undefined;
          return Object.fromEntries(
            (Object.keys(fallback) as PhysicalDockZone[]).map((zone) => {
              const saved = migrated?.[zone];
              if (!saved) return [zone, fallback[zone]];
              const panelIds = saved.panel_ids.filter(knownPanel);
              const activeTab = panelIds.includes(saved.active_tab) ? saved.active_tab : (panelIds[0] ?? '');
              return [zone, { panelIds, activeTab }];
            }),
          ) as typeof defaults.zones;
        };

        const savedLayoutVersion = pl.layout_version ?? 0;
        // Version 4 introduced the three-zone columns. Keep those split ratios
        // intact while applying the narrower v5 repair below.
        const legacyColumnLayout = savedLayoutVersion < 4;
        let designZones = restoreZones(pl.zones, defaults.zones);
        let runZones = !pl.run_zones || Object.keys(pl.run_zones).length === 0
          ? defaults.runZones
          : restoreZones(pl.run_zones, defaults.runZones);
        const restoreColumnRatios = (
          key: string,
          fallback: ColumnSplitRatios,
        ): ColumnSplitRatios => {
          const saved = pl.column_split_ratios?.[key];
          if (!saved || saved.length !== 3 || saved.some((ratio) => !Number.isFinite(ratio) || ratio < 0)) {
            return [...fallback];
          }
          const total = saved.reduce((sum, ratio) => sum + ratio, 0);
          if (total <= 0) return [...fallback];
          return saved.map((ratio) => ratio / total) as ColumnSplitRatios;
        };
        const migrateColumnRatios = (
          zones: typeof defaults.zones,
          side: 'left' | 'right',
          preferredFirst = 0.6,
        ): ColumnSplitRatios => {
          const occupied = COLUMN_ZONES[side].map((zone) => zones[zone].panelIds.length > 0);
          const occupiedCount = occupied.filter(Boolean).length;
          if (occupiedCount === 0) return [1, 0, 0];
          if (occupiedCount === 1) return occupied.map((value) => value ? 1 : 0) as ColumnSplitRatios;
          if (occupiedCount === 3) return [1 / 3, 1 / 3, 1 / 3];
          const first = Math.max(0.2, Math.min(0.8, preferredFirst));
          const second = 1 - first;
          return occupied.map((value, index) => {
            if (!value) return 0;
            return occupied.findIndex(Boolean) === index ? first : second;
          }) as ColumnSplitRatios;
        };
        const floatingPanels = restoreFloatingPanels(pl.floating_panels ?? []);
        const runFloatingPanels = restoreFloatingPanels(pl.run_floating_panels ?? []);
        let hiddenPanelIds = pl.hidden_panel_ids.filter(knownPanel);
        let runHiddenPanelIds = (pl.run_hidden_panel_ids ?? defaults.runHiddenPanelIds)
          .filter(knownPanel);

        // v6 adds Project Notes as a dockable panel. Existing layouts should
        // keep their current workspace until the user opens Notes from File or
        // Window; when opened, its registered default places it in the bottom dock.
        if (savedLayoutVersion < 6) {
          const notesAssignedInDesign = Object.values(designZones).some(
            (zone) => zone.panelIds.includes('notes'),
          ) || floatingPanels.some((panel) => panel.panelId === 'notes');
          const notesAssignedInRun = Object.values(runZones).some(
            (zone) => zone.panelIds.includes('notes'),
          ) || runFloatingPanels.some((panel) => panel.panelId === 'notes');
          if (!notesAssignedInDesign && !hiddenPanelIds.includes('notes')) {
            hiddenPanelIds = [...hiddenPanelIds, 'notes'];
          }
          if (!notesAssignedInRun && !runHiddenPanelIds.includes('notes')) {
            runHiddenPanelIds = [...runHiddenPanelIds, 'notes'];
          }
        }

        // v8 places the Design Outliner in the same right-side tab group as
        // Layers and Properties. Move only the v7 default-left placement;
        // explicitly floated or otherwise relocated Outliners stay put.
        if (savedLayoutVersion < 8) {
          const outlinerAssignedInDesign = Object.values(designZones).some(
            (zone) => zone.panelIds.includes('outliner'),
          ) || floatingPanels.some((panel) => panel.panelId === 'outliner');
          const topLeft = designZones['top-left'];
          const hasDefaultLeftOutliner = !floatingPanels.some((panel) => panel.panelId === 'outliner')
            && topLeft.panelIds[0] === 'outliner'
            && topLeft.activeTab === 'outliner';
          if (!outlinerAssignedInDesign || hasDefaultLeftOutliner) {
            const targetRightZone = COLUMN_ZONES.right.find(
              (zone) => designZones[zone].panelIds.includes('cuts_layers'),
            ) ?? COLUMN_ZONES.right.find(
              (zone) => designZones[zone].panelIds.includes('properties'),
            ) ?? 'top-right';
            const rightPanelIds = designZones[targetRightZone].panelIds.filter((id) => id !== 'outliner');
            const layersIndex = rightPanelIds.indexOf('cuts_layers');
            const insertIndex = layersIndex >= 0 ? layersIndex + 1 : rightPanelIds.length;
            rightPanelIds.splice(insertIndex, 0, 'outliner');
            designZones = {
              ...designZones,
              'top-left': {
                panelIds: topLeft.panelIds.filter((id) => id !== 'outliner'),
                activeTab: topLeft.activeTab === 'outliner'
                  ? (topLeft.panelIds.find((id) => id !== 'outliner') ?? '')
                  : topLeft.activeTab,
              },
              [targetRightZone]: {
                panelIds: rightPanelIds,
                activeTab: designZones[targetRightZone].activeTab || 'cuts_layers',
              },
            };
          }
          hiddenPanelIds = hiddenPanelIds.filter((id) => id !== 'outliner');
          if (!runHiddenPanelIds.includes('outliner')) {
            runHiddenPanelIds = [...runHiddenPanelIds, 'outliner'];
          }
        }

        // v9 changes only the previous untouched Design default tab order.
        // Any other order or panel composition is a customized workspace and
        // must remain exactly as the user arranged it.
        if (savedLayoutVersion < 9) {
          const previousDefaultOrder = ['cuts_layers', 'outliner', 'properties'];
          const defaultZone = (Object.keys(designZones) as PhysicalDockZone[]).find((zone) => {
            const ids = designZones[zone].panelIds;
            return ids.length === previousDefaultOrder.length
              && ids.every((id, index) => id === previousDefaultOrder[index]);
          });
          if (defaultZone) {
            designZones = {
              ...designZones,
              [defaultZone]: {
                ...designZones[defaultZone],
                panelIds: ['cuts_layers', 'properties', 'outliner'],
              },
            };
          }
        }

        // Before panels became fully dockable, Run's Move panel lived outside
        // the saved dock zones and was therefore persisted as hidden. The v4
        // migration carried that stale state forward, leaving Run with no left
        // panel. Repair only layouts where Move is genuinely unassigned; a
        // deliberately hidden or relocated Move tab remains untouched.
        const runMoveAssigned = Object.values(runZones).some(
          (zone) => zone.panelIds.includes('move'),
        ) || runFloatingPanels.some((panel) => panel.panelId === 'move');
        if (savedLayoutVersion < 5 && !runMoveAssigned) {
          const topLeft = runZones['top-left'];
          runZones = {
            ...runZones,
            'top-left': {
              panelIds: ['move', ...topLeft.panelIds.filter((id) => id !== 'move')],
              activeTab: 'move',
            },
          };
          runHiddenPanelIds = runHiddenPanelIds.filter((id) => id !== 'move');
        }
        const maxZ = [...floatingPanels, ...runFloatingPanels].reduce(
          (max, fp) => Math.max(max, fp.zIndex),
          0,
        );
        const sidePanelsVisible = pl.side_panels_visible ?? true;
        if (
          useProjectStore.getState().selectedObjectIds.length === 0
          && !hiddenPanelIds.includes('cuts_layers')
        ) {
          const layersZone = (Object.keys(designZones) as PhysicalDockZone[]).find(
            (zone) => designZones[zone].panelIds.includes('cuts_layers'),
          );
          if (layersZone) {
            designZones = {
              ...designZones,
              [layersZone]: { ...designZones[layersZone], activeTab: 'cuts_layers' },
            };
          }
        }
        const leftPanelWidth = pl.left_panel_width ?? DEFAULT_LEFT_PANEL_WIDTH;
        const bottomPanelHeight = pl.bottom_panel_height ?? 80;
        const runSizeFromShared = (shared: number, side: DockSide) => {
          const sideZones: readonly PhysicalDockZone[] = side === 'bottom' ? ['bottom'] : COLUMN_ZONES[side];
          const shows = (zones: typeof designZones, hidden: string[]) =>
            sideZones.some((zone) => zones[zone].panelIds.some((id) => !hidden.includes(id)));
          return getRunSizeFromShared(
            shared, side, shows(designZones, hiddenPanelIds), shows(runZones, runHiddenPanelIds),
          );
        };
        useUiStore.getState().setPanelLayout({
          layoutVersion: PANEL_LAYOUT_VERSION,
          zones: designZones,
          hiddenPanelIds,
          floatingPanels,
          upperSplitRatio: legacyColumnLayout ? defaults.upperSplitRatio : pl.upper_split_ratio,
          columnRatios: legacyColumnLayout ? {
            left: migrateColumnRatios(designZones, 'left'),
            right: migrateColumnRatios(designZones, 'right', pl.upper_split_ratio),
          } : {
            left: restoreColumnRatios('design_left', defaults.columnRatios.left),
            right: restoreColumnRatios('design_right', defaults.columnRatios.right),
          },
          runZones,
          runHiddenPanelIds,
          runFloatingPanels,
          runUpperSplitRatio: legacyColumnLayout
            ? defaults.runUpperSplitRatio
            : (pl.run_upper_split_ratio ?? defaults.runUpperSplitRatio),
          runColumnRatios: legacyColumnLayout ? {
            left: migrateColumnRatios(runZones, 'left'),
            right: migrateColumnRatios(
              runZones,
              'right',
              pl.run_upper_split_ratio ?? defaults.runUpperSplitRatio,
            ),
          } : {
            left: restoreColumnRatios('run_left', defaults.runColumnRatios.left),
            right: restoreColumnRatios('run_right', defaults.runColumnRatios.right),
          },
          rightPanelWidth: pl.right_panel_width,
          leftPanelWidth,
          bottomPanelHeight,
          runRightPanelWidth: pl.run_right_panel_width ?? runSizeFromShared(pl.right_panel_width, 'right'),
          runLeftPanelWidth: pl.run_left_panel_width ?? runSizeFromShared(leftPanelWidth, 'left'),
          runBottomPanelHeight: pl.run_bottom_panel_height ?? runSizeFromShared(bottomPanelHeight, 'bottom'),
          sidePanelsVisible,
          toolbarVisibility: normalizeToolbarVisibility(pl.toolbar_visibility),
        });
        useUiStore.setState({ nextFloatingZIndex: maxZ + 1, sidePanelsVisible });
      }
      // Startup welcome promo, decided after settings resolve.
      if (!backgroundWorkspace && shouldShowWelcome(settings)) {
        setStartupPromoRequested(true);
      }
    }).catch(() => {
      useNotificationStore
        .getState()
        .push(i18n.t('notifications.layout_restore_failed'), 'warning');
    }).finally(() => {
      setLayoutReady(true);
    });
    // Load persisted machine settings from backend. Optimization is
    // now part of the project and arrives via `loadProject()` below,
    // so the former `loadOptimizationSettings()` boot call is gone.
    void loadProfiles();
    void hydrateSession();
    // React Strict Mode intentionally replays mount effects in development.
    // Keep project initialization single-flight so two concurrent empty-project
    // checks cannot each create their own default C00 layer.
    if (!projectBootstrapStartedRef.current) {
      projectBootstrapStartedRef.current = true;
      void loadProject().then(() => {
        if (!useProjectStore.getState().project) {
          void useProjectStore.getState().createProject('Untitled Project');
        }
      });
    }

    if (!backgroundWorkspace) void showAdditionalLaserWindowNoticeOnce();
    void appService.takePendingNotices().then((notices) => {
      for (const notice of notices) {
        useNotificationStore.getState().push(wrapBackendError(notice), 'warning');
      }
    }).catch(() => {});

    // A host starts with a fresh document. Keep recovery files intact for
    // explicit recovery commands and the next interactive startup.
    if (backgroundWorkspace) return;
    // Check for recovery files on startup
    persistenceService.checkRecovery().then((files) => {
      if (files.length > 0) {
        setRecoveries(files);
      }
    }).catch(() => {
      useNotificationStore
        .getState()
        .push(i18n.t('notifications.recovery_check_failed'), 'warning');
    });
  }, [fetchStatus, fetchSettings, hydrateSession, loadProject, loadProfiles]);

  useEffect(() => {
    if (backgroundWorkspace) return;
    const timer = window.setTimeout(() => {
      void runStartupUpdateCheck();
    }, 12_000);
    return () => window.clearTimeout(timer);
  }, [runStartupUpdateCheck]);

  const resolveCameraDevice = useCallback(async (cameraId: string): Promise<CameraDeviceInfo> => {
    let devices = useCameraStore.getState().devices;
    let device = devices.find((candidate) => matchesCameraDevice(candidate, cameraId));
    if (!device) {
      await useCameraStore.getState().refreshDevices();
      devices = useCameraStore.getState().devices;
      device = devices.find((candidate) => matchesCameraDevice(candidate, cameraId));
    }
    if (!device) {
      throw new Error(`Camera '${cameraId}' not found`);
    }
    return device;
  }, []);

  const handleCameraCaptureBridgeRequest = useCallback(async (
    payload: CameraCaptureRequestedPayload,
  ) => {
    const requestId = payload.request_id;
    const cameraId = payload.camera_id;
    if (!requestId || !cameraId) return;
    const ownsCapture = claimCameraCapture();
    useCameraStore.setState({ loading: true, captureStage: 'capturing', error: null });
    try {
      const device = await resolveCameraDevice(cameraId);
      const capture = await captureProfileCameraFrame(device, useCameraStore.getState().devices);
      const frame = await cameraService.saveFrame(
        cameraId,
        capture.imageData,
        capture.widthPx,
        capture.heightPx,
        capture.mediaType,
      );
      await cameraService.completeCaptureRequest(requestId, frame, null);
      if (ownsCapture()) await useCameraStore.getState().refreshOverlayState();
    } catch (error) {
      await cameraService.completeCaptureRequest(
        requestId,
        null,
        error instanceof Error ? error.message : String(error),
      );
      if (ownsCapture()) useCameraStore.setState({
        error: error instanceof Error ? error.message : String(error),
      });
    } finally {
      if (ownsCapture()) useCameraStore.setState({ loading: false, captureStage: 'idle' });
    }
  }, [resolveCameraDevice]);

  // On macOS the window owns the camera, so autofocus asks it for each
  // focus image. The image goes straight to the waiting run.
  const handleBslFocusFrameRequest = useCallback(async (
    payload: CameraCaptureRequestedPayload,
  ) => {
    const requestId = payload.request_id;
    const cameraId = payload.camera_id;
    if (!requestId || !cameraId) return;
    try {
      const { focusRun } = useCameraStore.getState();
      if (!focusRun) throw new Error('The focus measurement was stopped.');
      const device = await resolveCameraDevice(cameraId);
      const capture = await captureBslFocusFrame(device, useCameraStore.getState().devices, focusRun);
      await machineService.completeBslFocusFrame(requestId, capture.imageData);
    } catch (error) {
      // The run may have ended already. Then there is nobody to tell.
      await machineService
        .failBslFocusFrame(requestId, error instanceof Error ? error.message : String(error))
        .catch(() => {});
    }
  }, [resolveCameraDevice]);

  const handleCameraOverlayRenderBridgeRequest = useCallback(async (
    payload: CameraOverlayRenderRequestedPayload,
  ) => {
    const requestId = payload.request_id;
    const outputPath = payload.options?.output_path;
    if (!requestId || !outputPath) return;
    const previousViewport = {
      offset: useUiStore.getState().viewportOffset,
      zoom: useUiStore.getState().zoom,
    };
    let restoreViewport = false;
    try {
      if (payload.options?.view !== 'current') {
        const project = useProjectStore.getState().project;
        const viewport = getCanvasViewportSize();
        if (project && viewport) {
          const fit = zoomToFitBounds(
            {
              min: { x: 0, y: 0 },
              max: {
                x: project.workspace.bed_width_mm,
                y: project.workspace.bed_height_mm,
              },
            },
            viewport.width,
            viewport.height,
          );
          useUiStore.getState().zoomToFit(fit.offset, fit.zoom);
          restoreViewport = true;
          await waitForWorkspacePaint();
        }
      }
      await useCameraStore.getState().refreshOverlayState();
      await waitForWorkspacePaint();
      const path = await exportCanvasScreenshot(outputPath, 'png', payload.options?.frame_id);
      await cameraService.completeOverlayRenderRequest(requestId, path, null);
    } catch (error) {
      await cameraService.completeOverlayRenderRequest(
        requestId,
        null,
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      if (restoreViewport) {
        useUiStore.getState().zoomToFit(previousViewport.offset, previousViewport.zoom);
      }
    }
  }, []);

  // Listen for backend events to verify the event bridge works.
  const handleAppEvent = useCallback((event: AppEvent) => {
    reportSettingsSaveFailure(event);
    const eventPayload = event.payload as {
      profile_id?: string | null;
      profile?: { id?: string | null };
    } | undefined;
    const profileId = eventPayload?.profile_id ?? eventPayload?.profile?.id ?? null;
    const activeProfileId = useMachineStore.getState().activeProfileId;
    if (event.type === 'app.settings.restored') {
      // Restoring replaces the machine profiles along with the preferences.
      void useMachineStore.getState().loadProfiles();
      usePreviewStore.getState().invalidate();
    }
    if (event.type === 'print_and_cut.changed') {
      const state = (event.payload as { state?: PrintAndCutStateSnapshot } | undefined)?.state;
      if (state) {
        usePrintAndCutStore.getState().applyState(state);
        usePreviewStore.getState().invalidate();
      }
    }
    if (
      event.type === 'app.settings.updated'
      || event.type === 'app.preferences.imported'
      || event.type === 'app.preferences.reset'
      || event.type === 'app.settings.restored'
    ) {
      const settings = (event.payload as { settings?: AppSettings } | undefined)?.settings;
      if (settings) {
        useAppStore.getState().applySettings(settings);
      }
    }
    if (
      event.type === 'profile.saved'
      || event.type === 'profile.deleted'
      || event.type === 'profile.activated'
      || event.type === 'profile.deactivated'
    ) {
      // A laser set up or chosen while connected may now run jobs: ask the
      // connection again, also when this window made the change itself.
      if (useMachineStore.getState().capabilities !== null) {
        void useMachineStore.getState().loadRuntimeCapabilities();
      }
      if (consumeSuppressedProfileEvent(event.type, profileId)) {
        return;
      }
      void useMachineStore.getState().loadProfiles();
      if (
        event.type === 'profile.activated'
        || event.type === 'profile.deactivated'
        || profileId === null
        || profileId === activeProfileId
      ) {
        usePreviewStore.getState().invalidate();
      }
    }
    const checkingDriver = !!useFirstUse.getState().current;
    if (event.type === 'job.tick_failed') finishDriverCheck('tickFailed');
    if (event.type === 'job.frame.started') {
      const payload = event.payload as { progress?: unknown } | undefined;
      const frameProgress = isJobProgressPayload(event.payload)
        ? event.payload
        : isJobProgressPayload(payload?.progress)
          ? payload.progress
          : null;
      useMachineStore.setState({
        activeJobPurpose: 'frame',
        ...(frameProgress ? { jobProgress: frameProgress, error: null } : {}),
      });
    } else if (event.type === 'job.api.started' && useAutoStartStore.getState().enabled) {
      const options = (event.payload as { options?: SessionJobOptions } | undefined)?.options;
      if (!options || !Array.isArray(options.selected_object_ids)) {
        useAutoStartStore.getState().stop(true);
      } else {
        const expected = sessionJobOptions(options, options.selected_object_ids);
        const { cut_selected_graphics, use_selection_origin, pause_between_layers = false } = expected;
        useUiStore.getState().updateJobOptions({ cut_selected_graphics, use_selection_origin, pause_between_layers });
        if (cut_selected_graphics || use_selection_origin) {
          useProjectStore.getState().selectObjects(expected.selected_object_ids);
        }
        const current = sessionJobOptions(useUiStore.getState().jobOptions, useProjectStore.getState().selectedObjectIds);
        if (matchesRepeat(expected, current)) {
          const allowAdvisories = (event.payload as { advisories?: boolean }).advisories === true;
          useAutoStartStore.setState({ repeatOptions: { ...expected, allowAdvisories } });
          useMachineStore.setState({ activeJobPurpose: 'job' });
        } else {
          useAutoStartStore.getState().stop(true);
        }
      }
    } else if (event.type === 'job.started') {
      // Clear any leftover frame tag without upgrading external/API jobs to a
      // locally initiated Start (auto-start requires activeJobPurpose === 'job').
      if (useMachineStore.getState().activeJobPurpose === 'frame') {
        useMachineStore.setState({ activeJobPurpose: null });
      }
    }
    if (JOB_PROGRESS_EVENT_TYPES.has(event.type) && isJobProgressPayload(event.payload)) {
      useMachineStore.setState({ jobProgress: event.payload, error: null });
    }
    if (event.type === 'machine.focus_lift') {
      const { state, below_start_mm: below } = event.payload as { state?: string; below_start_mm?: number };
      if (state === 'returning') {
        useNotificationStore.getState().push(i18n.t('notifications.focus_lift_returning'), 'info');
      } else if (state === 'left') {
        useAutoStartStore.getState().stop(true);
        if (typeof below !== 'number') return;
        const unit = useAppStore.getState().settings?.display_unit ?? 'mm';
        // The next job would start out of focus: keep the note until it is seen.
        useNotificationStore.getState().push(
          i18n.t('notifications.focus_lift_left', {
            distance: `${roundDisplayLength(mmToDisplay(Math.abs(below), unit), unit)} ${lengthUnitLabel(unit)}`,
          }),
          'warning',
          { autoDismissMs: null },
        );
      }
    }
    const isWindowUnfocused = () =>
      typeof document !== 'undefined'
      && (document.hidden || (typeof document.hasFocus === 'function' && !document.hasFocus()));
    const notifyJobFailedCue = () => {
      const machineState = useMachineStore.getState();
      const appSettings = useAppStore.getState().settings;
      const isRealJob = machineState.activeJobPurpose !== 'frame' && !machineState.connectionPreview;
      if (!isRealJob || checkingDriver) return;
      if (appSettings?.job_completion_sound !== false) {
        playJobFailedSound();
      }
      if (isWindowUnfocused()) {
        void appService.requestWindowAttention(true).catch(() => {});
      }
    };
    if (event.type === 'job.completed' && isJobProgressPayload(event.payload)) {
      const machineState = useMachineStore.getState();
      const appSettings = useAppStore.getState().settings;
      const unfocused = isWindowUnfocused();
      if ((event.payload.resent_line_batches ?? 0) > 0 && !machineState.connectionPreview) {
        // Jobs run unattended: keep the note until the user has seen it.
        useNotificationStore.getState().push(
          i18n.t('notifications.job_resent_lost_data'),
          'warning',
          { autoDismissMs: null },
        );
      }
      const part = event.payload.part;
      const isRealJob = machineState.activeJobPurpose !== 'frame' && !machineState.connectionPreview;
      if (part && machineState.activeJobPurpose !== 'frame') {
        useNotificationStore.getState().push(
          partDoneText(i18n.t, part),
          'success',
          unfocused ? { autoDismissMs: null } : undefined,
        );
      } else if (isRealJob && !checkingDriver) {
        const machineName = (
          machineState.profiles?.find((profile) => profile.id === machineState.activeProfileId)
          ?? appSettings?.machine_profiles?.find((profile) => profile.id === machineState.activeProfileId)
        )?.name?.trim();
        const time = formatClock(event.payload.elapsed_secs);
        const message = machineName
          ? i18n.t('notifications.job_completed_machine', { machine: machineName, time })
          : i18n.t('notifications.job_completed', { time });
        useNotificationStore.getState().push(
          message,
          'success',
          unfocused ? { autoDismissMs: null } : undefined,
        );
      }
      if (isRealJob && !checkingDriver) {
        if (appSettings?.job_completion_sound !== false) {
          playJobCompletedSound();
        }
        if (unfocused) {
          void appService.requestWindowAttention(false).catch(() => {});
        }
      }
      // Only a part started with this window's Start button can lead to the
      // next one starting by itself.
      if (part && machineState.activeJobPurpose === 'job') {
        useAutoStartStore.getState().partCompleted(part);
      }
      if (machineState.activeJobPurpose === 'frame') {
        useNotificationStore.getState().push(
          i18n.t('notifications.framing_completed'),
          'success',
        );
      } else if (!checkingDriver && !useFirstUse.getState().review && machineState.activeJobPurpose === 'job' && !machineState.connectionPreview) {
        void machineService.getMachineRuntimeState().then((runtime) => {
          if (!shouldOfferPostJobCompatibility(runtime)) return;
          const controllerKey = runtime.controller_driver ?? runtime.controller_model ?? 'unknown';
          const fingerprint = postJobPromptFingerprint(machineState.activeProfileId, controllerKey);
          try {
            if (fingerprint && shouldShowPostJobPrompt(fingerprint, window.localStorage)) {
              // Record the offer immediately so dismissing or ignoring the
              // notification is permanent for this profile/controller pair.
              if (!persistPostJobPromptOutcome(fingerprint, 'offered')) return;
              useNotificationStore.getState().push(
                i18n.t('feedback.post_job_question'),
                'info',
                {
                  actionLabel: i18n.t('feedback.post_job_completed'),
                  autoDismissMs: 10_000,
                  onAction: () => {
                    persistPostJobPromptOutcome(fingerprint, 'completed');
                    setFeedbackDialog({
                      kind: 'connectivity',
                      presentation: 'job_compatibility',
                      title: i18n.t('feedback.post_job_success_report_title'),
                      sourceContext: {
                        source: 'post_job_prompt',
                        feature: 'job_compatibility_success',
                      },
                    });
                  },
                },
              );
            }
          } catch {
            // Privacy settings may disable localStorage; job completion still succeeds normally.
          }
        }).catch(() => {
          // Compatibility outreach is optional. Runtime metadata failures must
          // never affect a completed job or create a generic prompt.
        });
      }
    }
    if (event.type === 'job.failed' && isJobProgressPayload(event.payload)) {
      notifyJobFailedCue();
      const message = event.payload.error_message?.trim();
      if (message) {
        // Jobs run unattended: keep the reason until the user has seen it.
        useMachineStore.setState({ lastJobFailure: localizeBackendMessage(message) });
        useNotificationStore.getState().push(wrapBackendError(message), 'error', {
          feedbackContext: { feature: 'job_failure' },
          autoDismissMs: null,
        });
      }
    }
    if (
      event.type === 'job.completed'
      || event.type === 'job.failed'
      || event.type === 'job.cancelled'
      || event.type === 'job.tick_failed'
      || event.type === 'machine.emergency_stop'
      || event.type === 'machine.disconnected'
    ) {
      bumpJobLifecycleGeneration();
    }
    if (
      event.type === 'job.failed'
      || event.type === 'job.cancelled'
      || event.type === 'machine.emergency_stop'
      || event.type === 'machine.disconnected'
    ) {
      // Anything but a clean finish hands the next part back to the operator.
      useFootPedalStore.getState().disarm();
      useAutoStartStore.getState().stop(true);
    }
    if (
      event.type === 'job.completed'
      || event.type === 'job.failed'
      || event.type === 'job.cancelled'
    ) {
      if (checkingDriver) {
        finishDriverCheck(event.type === 'job.completed' ? 'completed' : event.type === 'job.failed' ? 'failed' : 'cancelled');
      }
      useMachineStore.setState({ activeJobPurpose: null });
    }
    if (event.type === 'machine.emergency_stop_unconfirmed') {
      const payload = event.payload as { message?: unknown } | undefined;
      if (typeof payload?.message === 'string') {
        useMachineStore.getState().warnStopUnconfirmed(payload.message);
      }
    }
    if (event.type === 'machine.stop_confirmed') {
      useMachineStore.getState().clearStopWarning();
    }
    if (event.type === 'machine.emergency_stop') {
      useMachineStore.getState().clearStopWarning();
      useMachineStore.setState({
        bslFrame: null,
        jobProgress: null,
        activeJobPurpose: null,
        machineCoordinatesValid: false,
        error: null,
      });
    }
    if (event.type === 'machine.connected') {
      const payload = event.payload as { profile_sync?: { travel_mismatch?: boolean } } | undefined;
      if (payload?.profile_sync?.travel_mismatch) {
        useNotificationStore.getState().push(i18n.t('notifications.travel_mismatch',
          'Saved bed and controller travel differ. Check the work area and origin before framing or running a job.'), 'warning');
      }
    }
    if (event.type === 'job.sleep_protection_failed') {
      const payload = event.payload as { message?: unknown } | undefined;
      if (typeof payload?.message === 'string') {
        useNotificationStore.getState().push(wrapBackendError(payload.message), 'warning');
      }
    }
    if (event.type === 'job.tick_failed') {
      useFootPedalStore.getState().disarm();
      notifyJobFailedCue();
      const p = event.payload as { message?: unknown } | undefined;
      const message = typeof p?.message === 'string' && p.message.trim().length > 0
        ? p.message
        : i18n.t('notifications.machine.job_tick_failed');
      useMachineStore.setState({
        jobProgress: null,
        activeJobPurpose: null,
        error: message,
        loading: false,
        lastJobFailure: localizeBackendMessage(message),
      });
      useNotificationStore.getState().push(wrapBackendError(message), 'error', {
        feedbackContext: { feature: 'job_failure' },
        autoDismissMs: null,
      });
    }
    if (RECOVERY_REFRESH_EVENT_TYPES.has(event.type)) {
      void useJobRecoveryStore.getState().refresh();
    }
    if (event.type === 'machine.disconnected') {
      useJobRecoveryStore.getState().notifyHomeAborted();
      const payload = event.payload as { stop_warning?: unknown; message?: unknown } | undefined;
      if (typeof payload?.stop_warning === 'string' && payload.stop_warning.trim().length > 0) {
        useNotificationStore.getState().push(wrapBackendError(payload.stop_warning), 'warning');
      }
      if (typeof payload?.message === 'string' && payload.message.trim().length > 0) {
        useNotificationStore.getState().push(wrapBackendError(payload.message), 'warning');
      }
      const currentJobProgress = useMachineStore.getState().jobProgress;
      useMachineStore.setState({
        sessionState: 'disconnected',
        machineStatus: null,
        connectedPort: null,
        connectionPreview: false,
        machineCoordinatesValid: false,
        capabilities: null,
        loading: false,
        activeJobPurpose: null,
        jobProgress: isTerminalJobProgress(currentJobProgress) ? currentJobProgress : null,
      });
    }
    if (event.type === 'machine.homed') {
      useMachineStore.setState({ machineCoordinatesValid: true });
      useJobRecoveryStore.getState().notifyHomed();
    }
    if (event.type === 'galvo.io.foot_pedal_armed') {
      const p = event.payload as { armed?: boolean } | undefined;
      if (typeof p?.armed === 'boolean') {
        useFootPedalStore.getState().applyBackendArmed(p.armed);
      }
    }
    if (event.type === 'galvo.io.foot_pedal_triggered') {
      useFootPedalStore.getState().notifyTrigger();
    }
    if (event.type === 'galvo.io.stop_triggered') {
      useFootPedalStore.getState().applyBackendArmed(false);
      useNotificationStore
        .getState()
        .push(i18n.t('notifications.galvo_io_stop_triggered'), 'warning', {
          autoDismissMs: null,
        });
    }
    // Surface import feedback as toast
    if (event.type === 'project.import.auto_routed') {
      const p = event.payload as { reason?: string; to_layer_name?: string } | undefined;
      const layerName = p?.to_layer_name ?? i18n.t('notifications.another_layer');
      const message = p?.reason === 'raster_to_image_layer'
        ? i18n.t('notifications.routed_image', { layer: layerName })
        : i18n.t('notifications.routed_vector', { layer: layerName });
      useNotificationStore.getState().push(message, 'info');
    }
    if (event.type === 'project.import.completed') {
      const p = event.payload as {
        file_count?: number;
        object_ids?: unknown[];
        warnings?: unknown[];
      } | undefined;
      const fileCount = typeof p?.file_count === 'number' ? p.file_count : 0;
      const objectCount = Array.isArray(p?.object_ids) ? p.object_ids.length : 0;
      useNotificationStore.getState().push(i18n.t('notifications.import_complete', { fileCount, objectCount }), 'success');
      const warnings = Array.isArray(p?.warnings)
        ? p.warnings.filter((warning): warning is string => typeof warning === 'string')
        : [];
      if (warnings.length > 0) {
        useNotificationStore.getState().push(warnings.map(localizeImportWarning).join(' '), 'warning');
      }
    }
    if (event.type === 'project.import.oversized') {
      const p = event.payload as {
        width_mm?: number;
        height_mm?: number;
        bed_width_mm?: number;
        bed_height_mm?: number;
      } | undefined;
      const displayUnit = useAppStore.getState().settings?.display_unit ?? 'mm';
      const fmt = (mm: number) => roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit);
      useNotificationStore.getState().push(
        i18n.t('notifications.import_oversized', {
          width: fmt(p?.width_mm ?? 0),
          height: fmt(p?.height_mm ?? 0),
          bedWidth: fmt(p?.bed_width_mm ?? 0),
          bedHeight: fmt(p?.bed_height_mm ?? 0),
          unit: lengthUnitLabel(displayUnit),
        }),
        'warning',
      );
    }
    if (event.type === 'project.production.changed' && isProductionPayload(event.payload)) {
      // A count is not part of the plan: take it without reloading or re-planning.
      useProjectStore.getState().applyProductionRun(
        event.payload.enabled
          ? {
            parts_done: event.payload.parts_done,
            parts_wanted: event.payload.parts_wanted,
            laser_ms: typeof event.payload.laser_ms === 'number' ? event.payload.laser_ms : 0,
          }
          : null,
      );
    }
    if (event.type === 'project.variable_text.advanced') {
      // A completed job stepped a serial: show the next value and re-plan.
      void useProjectStore.getState().loadProject({ invalidatePreview: true });
    }
    if (event.type === 'project.api.document') {
      const { path, replaced } = event.payload as { path: string | null; replaced: boolean };
      void trackWorkspaceRefresh(useProjectStore.getState().loadProject({ invalidatePreview: replaced, document: { path, replaced } }));
    }
    if (event.type === 'project.design.transaction_applied' || event.type === 'project.workflow.applied') {
      const transactionId = (event.payload as { transaction_id?: string } | undefined)?.transaction_id;
      void trackWorkspaceRefresh(useProjectStore.getState().loadProject({ invalidatePreview: true }), transactionId);
    }
    if (event.type === 'art_library.workflow.applied') {
      void useArtLibraryStore.getState().loadLibraries();
    }
    if (event.type === 'camera.overlay.runtime.updated') {
      void useCameraStore.getState().refreshOverlayState();
    }
    if (event.type === 'camera.capture.requested') {
      void handleCameraCaptureBridgeRequest(event.payload as CameraCaptureRequestedPayload);
    }
    if (event.type === 'bsl.focus_frame.requested') {
      void handleBslFocusFrameRequest(event.payload as CameraCaptureRequestedPayload);
    }
    if (event.type === 'camera.overlay.render.requested') {
      void handleCameraOverlayRenderBridgeRequest(
        event.payload as CameraOverlayRenderRequestedPayload,
      );
    }
    if (event.type === 'camera.frame.dimension_mismatch') {
      const p = event.payload as CameraFrameDimensionMismatchPayload | undefined;
      const frameWidth = typeof p?.frame_width_px === 'number' ? p.frame_width_px : 0;
      const frameHeight = typeof p?.frame_height_px === 'number' ? p.frame_height_px : 0;
      const expectedWidth = typeof p?.expected_width_px === 'number' ? p.expected_width_px : 0;
      const expectedHeight = typeof p?.expected_height_px === 'number' ? p.expected_height_px : 0;
      useNotificationStore.getState().push(
        i18n.t('notifications.camera.dimension_mismatch', {
          frameWidth,
          frameHeight,
          expectedWidth,
          expectedHeight,
        }),
        'warning',
      );
    }
    if (event.type === 'app.close_requested') {
      // The backend held the window open because the project has unsaved
      // changes. Park the actual close behind the Save / Don't Save prompt.
      useUnsavedGuardStore.getState().request({
        // confirmWindowClose sets the confirmation flag AND closes the
        // window from the backend (browser window.close() is unreliable
        // in the webview).
        execute: () => appService.confirmWindowClose(),
      });
    }
    if (import.meta.env.DEV) {
      console.log('[Beam Bench] Event received:', event.type, event.payload);
    }
  }, [handleCameraCaptureBridgeRequest, handleCameraOverlayRenderBridgeRequest, handleBslFocusFrameRequest]);
  const handleAppEventSubscriptionError = useCallback((error: unknown) => {
    console.error('[Beam Bench] Failed to subscribe to app-event bridge', error);
    useNotificationStore
      .getState()
      .push(i18n.t('notifications.backend_subscribe_failed'), 'warning');
  }, []);
  const [workspaceListening, setWorkspaceListening] = useState(false);
  const onWorkspaceReady = useCallback(() => setWorkspaceListening(true), []);
  useEventListener('agent-workspace', handleWorkspaceRequest, handleAppEventSubscriptionError,
    backgroundWorkspace ? onWorkspaceReady : undefined);
  const workspaceStarted = useRef(false);
  const hasDocument = useProjectStore((s) => s.project != null);
  useEffect(() => {
    if (!backgroundWorkspace || workspaceStarted.current || !workspaceListening || !layoutReady || !hasDocument) return;
    workspaceStarted.current = true;
    void invoke('mark_frontend_ready').catch(handleAppEventSubscriptionError);
  }, [workspaceListening, layoutReady, hasDocument, handleAppEventSubscriptionError]);
  useEventListener('app-event', handleAppEvent, handleAppEventSubscriptionError);

  useEffect(() => {
    const handlePaste = (event: ClipboardEvent) => {
      if (isEditableEventTarget(event.target)) return;
      if (useUiStore.getState().textEditObjectId) return;
      if (useUiStore.getState().workspaceMode === 'run') return;
      void pasteClipboardArtworkFromEvent(event).catch((error) => {
        useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
      });
    };
    window.addEventListener('paste', handlePaste);
    return () => window.removeEventListener('paste', handlePaste);
  }, []);

  // Global keyboard shortcuts
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      // A simulation must never dispatch a shortcut or a macro to a live machine.
      if (testCenter?.isOpen()) return;
      const ctrl = e.ctrlKey || e.metaKey;
      const shift = e.shiftKey;
      const alt = e.altKey;
      const target = e.target as HTMLElement;
      const isInput = target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable;

      if (!isInput && !alt && NODE_EDIT_KEYS.has(e.key) && useUiStore.getState().activeTool === 'node') {
        return;
      }

      // Measure clears its measurement on the first Escape and leaves on the next.
      if (!isInput && e.key === 'Escape' && useUiStore.getState().activeTool === 'measure') return;

      if (!isInput && isNativeMenuOwnedShortcut(e)) {
        if (isJogLaserBrowserNavigationShortcut(e)) {
          e.preventDefault();
        }
        return;
      }

      // When text editing overlay is active, let the textarea handle all input
      if (useUiStore.getState().textEditObjectId && !e.ctrlKey && !e.metaKey) return;

      // dispatch user-defined macro hotkeys before built-in shortcuts.
      // Gated on !isInput so typing doesn't accidentally fire macros.
      if (!isInput) {
        const macros = useMacroStore.getState().macros;
        for (const macro of macros) {
          if (matchesHotkey(macro.hotkey, e)) {
            e.preventDefault();
            void useMacroStore.getState().runMacro(macro.id);
            return;
          }
        }
        const customHotkeys = useAppStore.getState().settings?.custom_hotkeys ?? {};
        const commandId = findCommandForKeyboardEvent(e, customHotkeys);
        if (commandId) {
          if (commandId === APP_COMMANDS.EDIT_PASTE && !hasClipboardData()) {
            return;
          }
          e.preventDefault();
          void executeAppCommand(commandId, nativeMenuDialogActions, { source: 'shortcut' });
          return;
        }
        if (defaultHotkeyIsOverriddenByEvent(e, customHotkeys)) {
          e.preventDefault();
          return;
        }
        const zoomCommand = zoomCommandForPlainKey(e);
        if (zoomCommand) {
          e.preventDefault();
          void executeAppCommand(zoomCommand, nativeMenuDialogActions, { source: 'shortcut' });
          return;
        }
      }

      const ps = useProjectStore.getState();
      const ui = useUiStore.getState();
      const selectedObjects = ps.project?.objects.filter((o) => ps.selectedObjectIds.includes(o.id)) ?? [];
      const singleSelectedObject = selectedObjects.length === 1 ? selectedObjects[0] : null;
      const anyLocked = selectedObjects.some((o) => o.locked);
      const selectionContext = createSelectionContext(
        ps.selectedObjectIds,
        ps.project?.objects ?? [],
        ui.hasClipboard,
        [],
        ps.project?.assets ?? [],
      );
      const blockTransform = (kind: 'position' | 'scale' | 'rotation') => {
        if (isTransformLocked(effectiveTransformLocks(selectedObjects), kind)) {
          notifyTransformLocked(kind);
          return true;
        }
        return false;
      };

      // --- Undo/Redo ---
      if (ctrl && e.key === 'z' && !shift && !isInput) {
        e.preventDefault();
        useUndoStore.getState().undo();
      } else if (ctrl && e.key === 'z' && shift && !isInput) {
        e.preventDefault();
        useUndoStore.getState().redo();
      }
      // --- File shortcuts ---
      else if (ctrl && e.key === 'n' && !alt && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.FILE_NEW);
      } else if (ctrl && e.key === 's' && !shift && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.FILE_SAVE);
      } else if (ctrl && e.key === 's' && shift && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.FILE_SAVE_AS);
      } else if (ctrl && e.key === 'o' && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.FILE_OPEN);
      } else if (ctrl && e.key === 'i' && !shift && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.FILE_IMPORT);
      } else if (ctrl && alt && e.key === 'n' && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.FILE_NOTES);
      } else if (ctrl && !shift && !alt && (e.key === 'P' || e.key === 'p') && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.FILE_PRINT, nativeMenuDialogActions, { source: 'shortcut' });
      } else if (ctrl && e.key === 'q' && !isInput) {
        e.preventDefault();
        void appService.requestWindowClose();
      }
      // --- Edit shortcuts ---
      else if (ctrl && e.key === 'a' && !isInput) {
        e.preventDefault();
        ps.selectAllObjects();
      } else if (ctrl && shift && e.key === 'I' && !isInput) {
        e.preventDefault();
        // Invert selection
        const project = ps.project;
        if (project) {
          const allIds = project.objects.map((o) => o.id);
          const selected = new Set(ps.selectedObjectIds);
          const inverted = allIds.filter((id) => !selected.has(id));
          ps.selectObjects(inverted);
        }
      } else if (ctrl && e.key === 'x' && !isInput) {
        e.preventDefault();
        if (!anyLocked) void clipboardCut([...ps.selectedObjectIds]);
      } else if (ctrl && e.key === 'c' && !isInput) {
        e.preventDefault();
        clipboardCopy([...ps.selectedObjectIds]);
      } else if (ctrl && e.key === 'v' && !isInput) {
        if (hasClipboardData()) {
          e.preventDefault();
          void clipboardPaste();
        }
      } else if (ctrl && e.key === 'd' && !isInput) {
        e.preventDefault();
        if (!anyLocked) void clipboardDuplicate([...ps.selectedObjectIds]);
      } else if ((e.key === 'Delete' || e.key === 'Backspace') && !isInput) {
        if (ps.selectedObjectIds.length > 0) {
          e.preventDefault();
          void executeAppCommand(APP_COMMANDS.EDIT_DELETE, nativeMenuDialogActions, { source: 'shortcut' });
        }
      }
      // --- Group/Ungroup ---
      else if (ctrl && e.key === 'g' && !shift && !isInput) {
        e.preventDefault();
        if (ps.selectedObjectIds.length >= 2 && !anyLocked) {
          void ps.groupObjects(ps.selectedObjectIds);
        }
      } else if (ctrl && e.key === 'u' && !isInput) {
        e.preventDefault();
        if (ps.selectedObjectIds.length === 1 && !anyLocked && singleSelectedObject?.data.type === 'group') {
          void ps.ungroupObjects(ps.selectedObjectIds[0]);
        }
      }
      // --- Snap toggle (moved from Ctrl+G to Ctrl+Shift+G) ---
      else if (ctrl && e.key === 'G' && shift && !isInput) {
        e.preventDefault();
        ui.toggleSnap();
      }
      // --- Transforms ---
      else if (ctrl && shift && e.key === 'H' && !isInput) {
        e.preventDefault();
        if (!blockTransform('scale') && ps.selectedObjectIds.length > 0) {
          void ps.flipObjects(ps.selectedObjectIds, 'horizontal');
        }
      } else if (ctrl && shift && e.key === 'V' && !isInput) {
        e.preventDefault();
        if (!blockTransform('scale') && ps.selectedObjectIds.length > 0) {
          void ps.flipObjects(ps.selectedObjectIds, 'vertical');
        }
      } else if (e.key === '.' && !ctrl && !isInput) {
        if (!blockTransform('rotation') && ps.selectedObjectIds.length > 0) {
          void ps.rotateObjects(ps.selectedObjectIds, 90);
        }
      } else if (e.key === ',' && !ctrl && !isInput) {
        if (!blockTransform('rotation') && ps.selectedObjectIds.length > 0) {
          void ps.rotateObjects(ps.selectedObjectIds, -90);
        }
      }
      // --- Arrangement ---
      else if (e.key === 'PageUp' && !ctrl && !isInput) {
        e.preventDefault();
        if (ps.selectedObjectIds.length === 1) void ps.pushDrawOrder(ps.selectedObjectIds[0], 'forward');
      } else if (e.key === 'PageDown' && !ctrl && !isInput) {
        e.preventDefault();
        if (ps.selectedObjectIds.length === 1) void ps.pushDrawOrder(ps.selectedObjectIds[0], 'backward');
      } else if (e.key === 'PageUp' && ctrl && !isInput) {
        e.preventDefault();
        if (ps.selectedObjectIds.length === 1) void ps.pushDrawOrder(ps.selectedObjectIds[0], 'front');
      } else if (e.key === 'PageDown' && ctrl && !isInput) {
        e.preventDefault();
        if (ps.selectedObjectIds.length === 1) void ps.pushDrawOrder(ps.selectedObjectIds[0], 'back');
      }
      // --- Arrow key nudge ---
      else if (
        (e.key === 'ArrowUp' || e.key === 'ArrowDown' || e.key === 'ArrowLeft' || e.key === 'ArrowRight') &&
        !isInput
      ) {
        // Never nudge while a text edit session is active. The global text-edit
        // guard above intentionally lets Ctrl/Meta combos through (so shortcuts
        // like save still work mid-edit), but Ctrl+Arrow must not move the
        // object being edited.
        if (ui.textEditObjectId || ui.workspaceMode === 'run') return;
        e.preventDefault();
        const step = ctrl && shift
          ? ui.nudgeStepFineMm / 10
          : ctrl
          ? ui.nudgeStepFineMm
          : shift
            ? ui.nudgeStepCoarseMm
            : ui.nudgeStepMm;
        const dx = e.key === 'ArrowLeft' ? -step : e.key === 'ArrowRight' ? step : 0;
        const dy = e.key === 'ArrowUp' ? -step : e.key === 'ArrowDown' ? step : 0;
        // Locked objects must not move — mirrors SelectTool's
        // selectionIncludesLockedObjects drag guard.
        if (!blockTransform('position') && ps.selectedObjectIds.length > 0 && !anyLocked) {
          void ps.nudgeObjects([...ps.selectedObjectIds], dx, dy);
        }
      }
      // --- Selection cycling (by creation order) ---
      else if (e.key === 'Tab' && !ctrl && !isInput && !e.defaultPrevented && shouldCanvasHandleTab(e.target)) {
        e.preventDefault();
        const project = ps.project;
        if (project && project.objects.length > 0) {
          const sorted = [...project.objects].sort((a, b) => {
            const ta = a.created_at ?? '';
            const tb = b.created_at ?? '';
            return ta < tb ? -1 : ta > tb ? 1 : 0;
          });
          const curIdx = ps.selectedObjectIds.length > 0
            ? sorted.findIndex((o) => o.id === ps.selectedObjectIds[0])
            : -1;
          const nextIdx = shift
            ? (curIdx <= 0 ? sorted.length - 1 : curIdx - 1)
            : ((curIdx + 1) % sorted.length);
          ps.selectObjects([sorted[nextIdx].id]);
        }
      }
      // --- View shortcuts ---
      else if (e.key === 'g' && !ctrl && !isInput) {
        ui.toggleGrid();
      } else if (ctrl && e.key === '0' && !isInput) {
        e.preventDefault();
        // Zoom to fit handled via zoomToFit in StatusBar — set to 100%
        ui.setZoom(100);
      } else if (e.key === 'F12' && !isInput) {
        e.preventDefault();
        ui.toggleSidePanels();
      } else if (e.key === 'Escape' && !isInput) {
        ui.setActiveTool('select');
      }
      // --- Tool shortcuts ---
      else if (ctrl && e.key === 'l' && !isInput) {
        e.preventDefault();
        ui.setActiveTool('line');
      } else if (ctrl && e.key === '`' && !isInput) {
        e.preventDefault();
        ui.setActiveTool('node');
      } else if (ctrl && e.key === 'k' && !isInput) {
        e.preventDefault();
        ui.setActiveTool('trim');
      }
      // --- Zoom shortcuts ---
      else if (ctrl && (e.key === '=' || e.key === '+') && !isInput) {
        e.preventDefault();
        ui.zoomIn();
      } else if (ctrl && e.key === '-' && !isInput) {
        e.preventDefault();
        ui.zoomOut();
      }
      // --- Vector/path shortcuts ---
      else if (ctrl && shift && e.key === 'C' && !isInput) {
        e.preventDefault();
        if (selectionContext.canConvertToPath) void ps.convertToPath(ps.selectedObjectIds[0]);
      } else if (ctrl && shift && (e.key === 'B' || e.key === 'b') && !isInput) {
        e.preventDefault();
        if (selectionContext.canConvertToBitmap && singleSelectedObject) {
          void ps.convertToBitmap(singleSelectedObject.id, 300);
        }
      } else if (alt && (e.key === 'T' || e.key === 't') && !ctrl && !shift && !isInput) {
        e.preventDefault();
        // Open Trace Image dialog instead of tracing directly
        if (singleSelectedObject?.data.type === 'raster_image') {
          setTraceDialogObjectId(singleSelectedObject.id);
        }
      } else if (alt && (e.key === 'I' || e.key === 'i') && !ctrl && !shift && !isInput) {
        e.preventDefault();
        // Open Adjust Image dialog instead of refreshing
        if (singleSelectedObject?.data.type === 'raster_image') {
          setAdjustDialogObjectId(singleSelectedObject.id);
        }
      } else if (alt && e.key === 'j' && !ctrl && !isInput) {
        e.preventDefault();
        // Same tolerance as the Edit menu and command palette entry points (0.05 mm)
        if (selectionContext.canClosePath) void ps.autoJoinShapes(ps.selectedObjectIds, 0.05);
      } else if (alt && shift && (e.key === 'O' || e.key === 'o') && !ctrl && !isInput) {
        e.preventDefault();
        if (selectionContext.canClosePath) void ps.optimizeShapes(ps.selectedObjectIds);
      } else if (alt && e.key === 'd' && !ctrl && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.EDIT_DELETE_DUPLICATES, nativeMenuDialogActions, { source: 'shortcut' });
      } else if (alt && e.key === 'b' && !ctrl && !isInput) {
        e.preventDefault();
        if (selectionContext.canBreakApart) void ps.breakApart(ps.selectedObjectIds[0]);
      } else if (alt && shift && (e.key === 't' || e.key === 'T') && !ctrl && !isInput) {
        e.preventDefault();
        ui.setActiveTool('tabs');
      }
      // --- Boolean shortcuts ---
      else if (alt && shift && (e.key === 'u' || e.key === 'U') && !ctrl && !isInput) {
        e.preventDefault();
        const objs = ps.project?.objects ?? [];
        const sel = ps.selectedObjectIds;
        const selObjs = objs.filter((o) => sel.includes(o.id));
        if (sel.length >= 2 && selObjs.every((o) => isBooleanCompatible(o, objs))) {
          if (sel.length === 2) {
            void ps.booleanUnion(sel[0], sel[1]);
          } else {
            void ps.booleanUnionMany(sel);
          }
        }
      } else if (alt && e.key === '-' && !ctrl && !isInput) {
        e.preventDefault();
        const objs = ps.project?.objects ?? [];
        const sel = ps.selectedObjectIds;
        const selObjs = objs.filter((o) => sel.includes(o.id));
        if (sel.length >= 2 && selObjs.every((o) => isBooleanCompatible(o, objs))) {
          if (sel.length === 2) {
            void ps.booleanSubtract(sel[0], sel[1]);
          } else {
            void ps.booleanSubtractMany(sel);
          }
        }
      } else if (alt && shift && (e.key === 'i' || e.key === 'I') && !ctrl && !isInput) {
        e.preventDefault();
        const objs = ps.project?.objects ?? [];
        const sel = ps.selectedObjectIds;
        const selObjs = objs.filter((o) => sel.includes(o.id));
        if (sel.length >= 2 && selObjs.every((o) => isBooleanCompatible(o, objs))) {
          if (sel.length === 2) {
            void ps.booleanIntersection(sel[0], sel[1]);
          } else {
            void ps.booleanIntersectionMany(sel);
          }
        }
      } else if (ctrl && e.key === 'w' && !isInput) {
        e.preventDefault();
        const objs = ps.project?.objects ?? [];
        const sel = ps.selectedObjectIds;
        const selObjs = objs.filter((o) => sel.includes(o.id));
        if (sel.length >= 2 && selObjs.every((o) => isBooleanCompatible(o, objs))) {
          void ps.booleanWeld(sel);
        }
      }
      // --- Paste in Place ---
      else if (alt && e.key === 'v' && !ctrl && !isInput) {
        e.preventDefault();
        void clipboardPasteInPlace();
      }
      // --- Export shortcuts ---
      else if (alt && e.key === 'x' && !ctrl && !isInput) {
        e.preventDefault();
        void runShortcutAsync(() => executeAppCommand(APP_COMMANDS.FILE_EXPORT));
      } else if (alt && shift && (e.key === 'L' || e.key === 'l') && !ctrl && !isInput) {
        e.preventDefault();
        void runShortcutAsync(() => executeAppCommand(APP_COMMANDS.FILE_SAVE_MACHINE_FILES, {}, { source: 'shortcut' }));
      }
      // --- Quick Help ---
      else if (e.key === 'F1' && !isInput) {
        e.preventDefault();
        void runShortcutAsync(() => appService.openExternalUrl(QUICK_HELP_DOCS_URL));
      }
      // --- Quick Offset (Alt+O) ---
      else if (alt && (e.key === 'o' || e.key === 'O') && !ctrl && !shift && !isInput) {
        e.preventDefault();
        if (ps.selectedObjectIds.length > 0) {
          void ps.offsetShapes(ps.selectedObjectIds, 1, 'outward');
        }
      }
      // --- Toggle Operation/Wireframe display (Alt+Shift+W) ---
      else if (alt && shift && (e.key === 'w' || e.key === 'W') && !ctrl && !isInput) {
        e.preventDefault();
        void executeAppCommand(APP_COMMANDS.WINDOW_TOGGLE_OPERATION_WIREFRAME, nativeMenuDialogActions, { source: 'shortcut' });
      }
      // --- Boolean Assistant (Ctrl+B / Cmd+B) ---
      else if (ctrl && !shift && (e.key === 'b' || e.key === 'B') && !isInput) {
        e.preventDefault();
        const objs = ps.project?.objects ?? [];
        const sel = ps.selectedObjectIds;
        const selObjs = objs.filter((o) => sel.includes(o.id));
        if (sel.length === 2 && selObjs.every((o) => isBooleanCompatible(o, objs))) {
          void executeAppCommand(APP_COMMANDS.TOOLS_BOOLEAN_ASSISTANT, nativeMenuDialogActions, { source: 'shortcut' });
        } else {
          useNotificationStore.getState().push(i18n.t('notifications.boolean_needs_two'), 'warning');
        }
      }
      // --- Frame Selection ---
      else if (ctrl && shift && e.key === 'A' && !isInput) {
        e.preventDefault();
        // Zoom to fit all objects — reset to 100% and center
        ui.setZoom(100);
        ui.setViewportOffset({ x: 0, y: 0 });
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [nativeMenuDialogActions]);

  const handleRestore = async (path: string) => {
    try {
      const restored = await persistenceService.restoreRecovery(path);
      restoreRecoveredProject(restored.project, restored.path);
      useNotificationStore.getState().push(i18n.t('notifications.project_restored'), 'success');
      setRecoveries((prev) => prev.filter((r) => r.path !== path));
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  };

  const handleDiscard = async (path: string) => {
    try {
      await persistenceService.discardRecovery(path);
      setRecoveries((prev) => prev.filter((r) => r.path !== path));
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  };

  const handleDiscardAll = async () => {
    const { discardedPaths, failedProjectNames } = await discardRecoveryBatch(
      recoveries,
      (path) => persistenceService.discardRecovery(path),
    );

    setRecoveries((prev) => prev.filter((r) => !discardedPaths.has(r.path)));

    if (failedProjectNames.length > 0) {
      const detail = failedProjectNames.slice(0, 3).join(', ');
      const suffix = failedProjectNames.length > 3 ? ', ...' : '';
      useNotificationStore
        .getState()
        .push(i18n.t('notifications.discard_recovery_failed', { count: failedProjectNames.length, detail: detail + suffix }), 'error');
    }
  };

  return (
    <>
      <NativeMenuBridge dialogActions={nativeMenuDialogActions} />
      <AgentSelectionSyncBridge />
      <WindowTitleBridge />
      <OnboardingHost>
        <FeedbackErrorBoundary>
          {/* Panel mount effects must save the restored layout, not startup defaults. */}
          {layoutReady && <AppShell />}
        </FeedbackErrorBoundary>
        {layoutReady && <OnboardingNewsNotice onSetupKnownController={setNoticeSetup} />}
        {duplicateReview && <DeleteDuplicatesDialog duplicateCount={duplicateReview.count}
          onCancel={() => setDuplicateReview(null)} onConfirm={duplicateReview.apply} />}
        {agentDock && <DockDialog objectIds={agentDock} onClose={() => setAgentDock(null)} />}
        {agentSetup && <DeviceSettingsDialog onClose={() => setAgentSetup(false)} />}
        {noticeSetup && <DeviceSettingsDialog initialSetup={noticeSetup} onClose={() => setNoticeSetup(undefined)} />}
      </OnboardingHost>
      <ToastContainer />
      {updateDialogOpen && <UpdateDialog />}
      {welcomeDialogOpen && <WelcomeDialog />}
      {recoveries.length > 0 && !recoveryDismissed && (
        <RecoveryDialog
          recoveries={recoveries}
          onRestore={handleRestore}
          onDiscard={handleDiscard}
          onDiscardAll={handleDiscardAll}
          onClose={() => setRecoveryDismissed(true)}
        />
      )}
      {testCenter && <testCenter.Host />}
      {showAboutDialog && (
        <AboutDialog onClose={() => setShowAboutDialog(false)} />
      )}
      {showSettingsDialog && (
        <SettingsDialog onClose={() => setShowSettingsDialog(false)} />
      )}
      {showHotkeyEditorDialog && (
        <HotkeyEditorDialog onClose={() => setShowHotkeyEditorDialog(false)} />
      )}
      {traceDialogObjectId && (
        <TraceImageDialog objectId={traceDialogObjectId} onClose={() => setTraceDialogObjectId(null)} />
      )}
      {adjustDialogObjectId && (
        <AdjustImageDialog objectId={adjustDialogObjectId} onClose={() => setAdjustDialogObjectId(null)} />
      )}
      {booleanAssistantObjectIds && (
        <BooleanAssistantDialog
          objectIds={booleanAssistantObjectIds}
          onClose={() => setBooleanAssistantObjectIds(null)}
        />
      )}
      {personalizeTextObjectId && <TextPersonalizationDialog objectId={personalizeTextObjectId} onClose={() => setPersonalizeTextObjectId(null)} />}
      {barcodeDialog && (
        <BarcodeDialog layerId={barcodeDialog.layerId} objectId={barcodeDialog.objectId} onClose={() => setBarcodeDialog(null)} />
      )}
      {copyAlongPathDialogState && (
        <CopyAlongPathDialog
          objectIds={copyAlongPathDialogState.objectIds}
          pathObjectId={copyAlongPathDialogState.pathObjectId}
          onClose={() => setCopyAlongPathDialogState(null)}
        />
      )}
      {nestDialogObjectIds && (
        <NestDialog objectIds={nestDialogObjectIds} onClose={() => setNestDialogObjectIds(null)} />
      )}
      {closeToleranceObjectIds && (
        <CloseSelectedPathsWithToleranceDialog
          objectIds={closeToleranceObjectIds}
          onClose={() => setCloseToleranceObjectIds(null)}
        />
      )}
      {deleteDuplicatesCount !== null && (
        <DeleteDuplicatesDialog
          duplicateCount={deleteDuplicatesCount}
          onCancel={() => resolveDeleteDuplicatesDialog(false)}
          onConfirm={() => resolveDeleteDuplicatesDialog(true)}
        />
      )}
      {showMaterialTestDialog && (
        <MaterialTestDialog onClose={() => setShowMaterialTestDialog(false)} />
      )}
      {showPrintDialog && (
        <PrintDialog onClose={() => setShowPrintDialog(false)} />
      )}
      {showFocusTestDialog && (
        <FocusTestDialog onClose={() => setShowFocusTestDialog(false)} />
      )}
      {showIntervalTestDialog && (
        <IntervalTestDialog onClose={() => setShowIntervalTestDialog(false)} />
      )}
      {showPrintAndCutDialog && (
        <PrintAndCutDialog onClose={() => setShowPrintAndCutDialog(false)} />
      )}
      {showPinPointDialog && (
        <PinPointPositioningDialog onClose={() => setShowPinPointDialog(false)} />
      )}
      {feedbackDialog && (
        <FeedbackReportDialog
          kind={feedbackDialog.kind}
          presentation={feedbackDialog.presentation}
          machineTestController={feedbackDialog.machineTestController}
          title={feedbackDialog.title}
          description={feedbackDialog.description}
          notes={feedbackDialog.notes}
          sourceContext={feedbackDialog.sourceContext}
          onClose={() => setFeedbackDialog(null)}
        />
      )}
      <PreviewGenerationDialog />
      <ArtworkBoundsDialog />
      <NestingOverlay />
      <PdfPagePickerDialog />
      <UnsavedChangesDialog />
      <PreviewWindowBridge />
      <ContinueJobPreviewBridge />
    </>
  );
}

export default App;
