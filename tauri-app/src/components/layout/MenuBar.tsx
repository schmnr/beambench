import type { ControllerSetup } from '../../types/onboarding';
import { isUserCancel } from '../../utils/userCancel';
import { useState, useRef, useEffect, type FocusEvent as ReactFocusEvent, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import i18n, { SUPPORTED_LOCALES, getLocaleDisplayName } from '../../i18n';
import { MENU_LABEL_KEYS, type MenuLabelEnglish } from '../../i18n/menuLabelKeys';
import type { AlignmentType, DistributionDirection } from '../../types/project';
import { useProjectStore } from '../../stores/projectStore';
import { jobCanResume, supportsPause } from '../../utils/machineCapabilities';
import { machineFileExportTarget } from '../../utils/machineFileExport';
import { useMachineStore } from '../../stores/machineStore';
import { reportedPosition } from '../../utils/workspaceCoordinates';
import { panelUnusedByMachine, supportsFocusTest, useActiveMachineIsGalvo } from '../../utils/galvoUi';
import { usePreviewStore } from '../../stores/previewStore';
import { useUiStore } from '../../stores/uiStore';
import { useAppStore } from '../../stores/appStore';
import { useUndoStore } from '../../stores/undoStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { useUpdateStore } from '../../stores/updateStore';
import { appService } from '../../services/appService';
import { saveSettingsOrNotify } from '../../services/settingsSaveFailure';
import { openFeedbackReport } from '../../feedbackEvents';
import { getAppCommandState, executeAppCommand, QUICK_HELP_DOCS_URL, type AppCommandDialogActions } from '../../commands/appCommands';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import { getEffectiveHotkey } from '../../commands/commandRegistry';
import { formatHotkeyLabel } from '../../commands/hotkeyLabel';
import { isMacPlatform } from '../../utils/platform';
import { MachineProfileDialog } from '../machine/MachineProfileDialog';
import { testCenter } from '../dialogs/virtual/entry';
import { DeviceSettingsDialog } from '../dialogs/DeviceSettingsDialog';
import { SettingsDialog } from '../settings/SettingsDialog';
import { AboutDialog } from '../settings/AboutDialog';
import { BooleanAssistantDialog } from '../dialogs/BooleanAssistantDialog';
import { TraceImageDialog } from '../dialogs/TraceImageDialog';
import { AdjustImageDialog } from '../dialogs/AdjustImageDialog';
import { BarcodeDialog } from '../dialogs/BarcodeDialog';
import { MaterialTestDialog } from '../dialogs/MaterialTestDialog';
import { FocusTestDialog } from '../dialogs/FocusTestDialog';
import { IntervalTestDialog } from '../dialogs/IntervalTestDialog';
import { PrintAndCutDialog } from '../dialogs/PrintAndCutDialog';
import { PinPointPositioningDialog } from '../dialogs/PinPointPositioningDialog';
import { PrintDialog } from '../dialogs/PrintDialog';
import { CopyAlongPathDialog } from '../dialogs/CopyAlongPathDialog';
import { NestDialog } from '../dialogs/NestDialog';
import {
  createSelectionContext,
  isClosedVectorCompatible,
  isMeshDeformCompatible,
  orderSelectedObjects,
  pickLastSelectedVectorGuide,
  resolveEffectiveData,
} from '../../commands/selectionContext';
import type { RecentFile } from '../../types/commands';

const MODIFIER_GRID_ARRAY = 'grid_array' as const;
const MODIFIER_CIRCULAR_ARRAY = 'circular_array' as const;
import { findAutoGroupCandidates } from '../../utils/autoGroupCandidates';
import {
  WINDOW_ARTWORK_DISPLAY_ITEMS,
  WINDOW_PANEL_MENU_ITEMS,
  WINDOW_PANEL_NAVIGATION_ITEMS,
  WINDOW_TOOLBAR_MENU_ITEMS,
} from '../../commands/windowMenuDefinitions';

const EMPTY_RECENT_FILES: RecentFile[] = [];
const EMPTY_CUSTOM_HOTKEYS: Record<string, string> = {};
const noop = () => undefined;
const APP_NAME = 'Beam Bench';
const BRAND_MARK = '\u25c6';
const CHECK_MARK = '\u2713';

export function MenuBar() {
  const { t } = useTranslation();
  const importFiles = useProjectStore((s) => s.importFiles);
  const project = useProjectStore((s) => s.project);
  const selectedLayerId = useProjectStore((s) => s.selectedLayerId);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const groupObjects = useProjectStore((s) => s.groupObjects);
  const ungroupObjects = useProjectStore((s) => s.ungroupObjects);
  const lockObjects = useProjectStore((s) => s.lockObjects);
  const unlockObjects = useProjectStore((s) => s.unlockObjects);
  const pushDrawOrder = useProjectStore((s) => s.pushDrawOrder);
  const breakApart = useProjectStore((s) => s.breakApart);
  const moveObjectsTogether = useProjectStore((s) => s.moveObjectsTogether);
  const alignObjects = useProjectStore((s) => s.alignObjects);
  const distributeObjects = useProjectStore((s) => s.distributeObjects);
  const mirrorAcrossLine = useProjectStore((s) => s.mirrorAcrossLine);
  const sidePanelsVisible = useUiStore((s) => s.sidePanelsVisible);
  const toggleSidePanels = useUiStore((s) => s.toggleSidePanels);
  const hasClipboard = useUiStore((s) => s.hasClipboard);
  const panelLayout = useUiStore((s) => s.panelLayout);
  const toolbarVisibility = panelLayout.toolbarVisibility;
  const workspaceMode = useUiStore((s) => s.workspaceMode);
  const activeTool = useUiStore((s) => s.activeTool);
  const hiddenPanelIds = workspaceMode === 'run'
    ? panelLayout.runHiddenPanelIds
    : panelLayout.hiddenPanelIds;
  const recentFiles = useAppStore((s) => s.settings?.recent_files) ?? EMPTY_RECENT_FILES;
  const displayLanguage = useAppStore((s) => s.settings?.display_language ?? 'en');
  const customHotkeys = useAppStore((s) => s.settings?.custom_hotkeys ?? EMPTY_CUSTOM_HOTKEYS);
  const shortcutFor = (commandId: string) => getEffectiveHotkey(commandId, customHotkeys) ?? undefined;
  const fetchSettings = useAppStore((s) => s.fetchSettings);
  const checkForUpdates = useUpdateStore((s) => s.checkForUpdates);

  const sessionState = useMachineStore((s) => s.sessionState);
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const hasLaserPosition = useMachineStore((s) => reportedPosition(s, 'machine_position') !== null);
  const galvo = useActiveMachineIsGalvo();
  const activeProfile = useMachineStore((s) => s.profiles.find((p) => p.id === s.activeProfileId));
  const runtimeControllerModel = useMachineStore((s) => (s.connectionPreview ? null : s.runtimeControllerModel));
  const machineFileExport = machineFileExportTarget(activeProfile, runtimeControllerModel);
  const focusTest = useMachineStore(supportsFocusTest);
  const jobProgress = useMachineStore((s) => s.jobProgress);
  const loading = useMachineStore((s) => s.loading);
  const refreshPorts = useMachineStore((s) => s.refreshPorts);
  const disconnect = useMachineStore((s) => s.disconnect);
  const home = useMachineStore((s) => s.home);
  const unlock = useMachineStore((s) => s.unlock);
  const runPreflight = useMachineStore((s) => s.runPreflight);
  const startJob = useMachineStore((s) => s.startJob);
  const pauseJob = useMachineStore((s) => s.pauseJob);
  const resumeJob = useMachineStore((s) => s.resumeJob);
  const cancelJob = useMachineStore((s) => s.cancelJob);
  const emergencyStop = useMachineStore((s) => s.emergencyStop);
  const setWorkOrigin = useMachineStore((s) => s.setWorkOrigin);
  const previewState = usePreviewStore((s) => s.state);
  const generatePreview = usePreviewStore((s) => s.generatePreview);

  const zoomIn = useUiStore((s) => s.zoomIn);
  const zoomOut = useUiStore((s) => s.zoomOut);
  const toggleGrid = useUiStore((s) => s.toggleGrid);
  const toggleSnap = useUiStore((s) => s.toggleSnap);
  const toggleSnapToObjects = useUiStore((s) => s.toggleSnapToObjects);
  const gridVisible = useUiStore((s) => s.gridVisible);
  const snapToGrid = useUiStore((s) => s.snapToGrid);
  const snapToObjects = useUiStore((s) => s.snapToObjects);
  const togglePreview = usePreviewStore((s) => s.togglePreview);
  const previewWindowOpen = usePreviewStore((s) => s.previewWindowOpen);
  const artworkDisplayMode = useUiStore((s) => s.artworkDisplayMode);
  const smoothEdges = useUiStore((s) => s.smoothEdges);

  const canUndo = useUndoStore((s) => s.canUndo);
  const canRedo = useUndoStore((s) => s.canRedo);

  const [openMenu, setOpenMenu] = useState<string | null>(null);
  const [showProfileDialog, setShowProfileDialog] = useState(false);
  const [setupTarget, setSetupTarget] = useState<ControllerSetup>();
  const [showDeviceSettingsDialog, setShowDeviceSettingsDialog] = useState(false);
  const [showSettingsDialog, setShowSettingsDialog] = useState(false);
  const [showAboutDialog, setShowAboutDialog] = useState(false);
  const [copyAlongPathDialogState, setCopyAlongPathDialogState] = useState<{ objectIds: string[]; pathObjectId: string } | null>(null);
  const [nestDialogObjectIds, setNestDialogObjectIds] = useState<string[] | null>(null);
  const [booleanAssistantObjectIds, setBooleanAssistantObjectIds] = useState<string[] | null>(null);
  const [traceDialogObjectId, setTraceDialogObjectId] = useState<string | null>(null);
  const [adjustDialogObjectId, setAdjustDialogObjectId] = useState<string | null>(null);
  const [barcodeDialogLayerId, setBarcodeDialogLayerId] = useState<string | null>(null);
  const [showMaterialTestDialog, setShowMaterialTestDialog] = useState(false);
  const [showPrintDialog, setShowPrintDialog] = useState(false);
  const [showFocusTestDialog, setShowFocusTestDialog] = useState(false);
  const [showIntervalTestDialog, setShowIntervalTestDialog] = useState(false);
  const [showPrintAndCutDialog, setShowPrintAndCutDialog] = useState(false);
  const [showPinPointDialog, setShowPinPointDialog] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const startInFlightRef = useRef(false);
  const [startInFlight, setStartInFlight] = useState(false);
  const ml = (label: MenuLabelEnglish) => t(MENU_LABEL_KEYS[label]);
  const mlDynamic = (label: string) => {
    const key = MENU_LABEL_KEYS[label as MenuLabelEnglish];
    return key ? t(key) : label;
  };

  // Load recent files when File menu opens
  useEffect(() => {
    if (openMenu === 'file') {
      void fetchSettings();
    }
  }, [fetchSettings, openMenu]);

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    document.addEventListener('mousedown', handleClickOutside);
    return () => document.removeEventListener('mousedown', handleClickOutside);
  }, []);

  const runMenuAsync = async (action: () => unknown | Promise<unknown>) => {
    try {
      await action();
    } catch (e) {
      if (isUserCancel(e)) {
        return;
      }
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  };

  const handleImport = () => {
    setOpenMenu(null);
    if (!project) return;
    const layerId = selectedLayerId ?? project.layers[0]?.id ?? '';
    importFiles(layerId);
  };

  const handleExportArtwork = async () => {
    setOpenMenu(null);
    await executeAppCommand(APP_COMMANDS.FILE_EXPORT);
  };

  const handleSaveMachineFiles = async () => {
    setOpenMenu(null);
    await executeAppCommand(APP_COMMANDS.FILE_SAVE_MACHINE_FILES);
  };

  const handleConnect = () => {
    setOpenMenu(null);
    void refreshPorts();
    setShowDeviceSettingsDialog(true);
  };

  const handleDisconnect = async () => {
    setOpenMenu(null);
    await disconnect();
  };

  const handleHome = async () => {
    setOpenMenu(null);
    await home();
  };

  const handleUnlock = async () => {
    setOpenMenu(null);
    await unlock();
  };

  const handleRunPreflight = async () => {
    setOpenMenu(null);
    const report = await runPreflight();
    if (report) {
      useMachineStore.getState().openPreflightDialog();
    }
  };

  const handleStartJob = async () => {
    setOpenMenu(null);
    if (startInFlightRef.current) return;

    startInFlightRef.current = true;
    setStartInFlight(true);
    const stopGeneration = useMachineStore.getState().emergencyStopGeneration;

    try {
      let previewReady = previewState === 'current';
      if (!previewReady) {
        previewReady = await generatePreview();
      }
      if (!previewReady || useMachineStore.getState().emergencyStopGeneration !== stopGeneration) {
        return;
      }

      const report = await runPreflight();
      if (!report || useMachineStore.getState().emergencyStopGeneration !== stopGeneration) return;
      if (report.outcome === 'pass') {
        await startJob();
      } else {
        useMachineStore.getState().openPreflightDialog();
      }
    } finally {
      startInFlightRef.current = false;
      setStartInFlight(false);
    }
  };

  const handlePauseJob = async () => {
    setOpenMenu(null);
    await pauseJob();
  };

  const handleResumeJob = async () => {
    setOpenMenu(null);
    await resumeJob();
  };

  const handleCancelJob = async () => {
    setOpenMenu(null);
    await cancelJob();
  };

  const handleEmergencyStop = async () => {
    setOpenMenu(null);
    await emergencyStop();
  };

  const handleSetOrigin = async () => {
    setOpenMenu(null);
    await setWorkOrigin();
  };

  const handleProfiles = () => {
    setOpenMenu(null);
    setShowProfileDialog(true);
  };

  const handleDeviceSettings = () => {
    setOpenMenu(null);
    setShowDeviceSettingsDialog(true);
  };

  const handleGroup = async () => {
    setOpenMenu(null);
    if (selectedObjectIds.length >= 2) {
      await groupObjects(selectedObjectIds);
    }
  };

  const handleUngroup = async () => {
    setOpenMenu(null);
    if (selectedObjectIds.length === 1) {
      await ungroupObjects(selectedObjectIds[0]);
    }
  };

  const handleCopyAlongPath = async () => {
    setOpenMenu(null);
    const guide = copyAlongGuideObject;
    if (!guide) return;
    const sourceIds = selectionOrderedObjects
      .filter((o) => o.id !== guide.id)
      .map((o) => o.id);
    if (sourceIds.length === 0) return;
    setCopyAlongPathDialogState({
      objectIds: sourceIds,
      pathObjectId: guide.id,
    });
  };

  const handleAlign = async (alignmentType: AlignmentType) => {
    setOpenMenu(null);
    if (selectedObjectIds.length < 2) return;
    await alignObjects(selectedObjectIds, alignmentType);
  };

  const handleDistribute = async (direction: DistributionDirection) => {
    setOpenMenu(null);
    if (selectedObjectIds.length < 3) return;
    await distributeObjects(selectedObjectIds, direction);
  };

  const handleMoveTogether = async (axis: 'horizontal' | 'vertical') => {
    setOpenMenu(null);
    await moveObjectsTogether(axis);
  };

  const handleMirrorAcrossLine = async () => {
    setOpenMenu(null);
    await mirrorAcrossLine();
  };

  const menuCommandDialogs: AppCommandDialogActions = {
    openPrint: () => setShowPrintDialog(true),
    openTraceImage: setTraceDialogObjectId,
    openAdjustImage: setAdjustDialogObjectId,
    openBarcode: setBarcodeDialogLayerId,
    openOffset: (objectIds) => useUiStore.getState().openModifierProperties('offset', objectIds),
    openBooleanAssistant: (objectIds) => setBooleanAssistantObjectIds([...objectIds]),
    openGridArray: (objectIds) => useUiStore.getState().openModifierProperties('grid_array', objectIds),
    openCircularArray: (objectIds) => useUiStore.getState().openModifierProperties('circular_array', objectIds),
    openCopyAlongPath: (objectIds, pathObjectId) => setCopyAlongPathDialogState({ objectIds: [...objectIds], pathObjectId }),
    openNest: (objectIds) => setNestDialogObjectIds([...objectIds]),
  };

  const handleAppCommand = async (commandId: string) => {
    setOpenMenu(null);
    await executeAppCommand(commandId, menuCommandDialogs, { source: 'menu' });
  };

  const handleOpenRecent = (path: string) => {
    setOpenMenu(null);
    void executeAppCommand(APP_COMMANDS.FILE_OPEN_RECENT, menuCommandDialogs, { filePath: path, source: 'menu' });
  };

  const isConnected = sessionState === 'ready' || sessionState === 'running' || sessionState === 'paused' || sessionState === 'alarm';
  const isAnyConnection = sessionState !== 'disconnected';
  const canHome = isConnected && machineStatus?.run_state === 'idle';
  const canUnlock = sessionState === 'alarm';
  const canRunPreflight = sessionState === 'ready' && machineStatus?.run_state === 'idle';
  const canStartJob =
    sessionState === 'ready' &&
    machineStatus?.run_state === 'idle' &&
    !loading &&
    previewState !== 'generating' &&
    !startInFlight;
  const pauseAvailable = useMachineStore(supportsPause);
  const canPauseJob = jobProgress?.state === 'running';
  const canResumeJob = jobCanResume(jobProgress);
  const canCancelJob =
    jobProgress?.state === 'preparing' || jobProgress?.state === 'running' || jobProgress?.state === 'paused';
  // Shared selection context (used by both MenuBar and context menu)
  const selCtx = createSelectionContext(
    selectedObjectIds,
    project?.objects ?? [],
    hasClipboard,
    hiddenPanelIds,
    project?.assets ?? [],
  );
  const {
    hasSelection, selectedObjects, singleSelected: singleSelectedObject,
    canGroup, canUngroup, canMutate, canConvertToPath, canClosePath, canBreakApart,
    canConvertToBitmap: canConvertToBitmapCtx,
  } = selCtx;
  const booleanPending = useProjectStore((s) => s.booleanPending);
  const canBoolean = selCtx.canBoolean && !booleanPending;
  const hasMovableSelection = selectedObjects.some((object) => !object.locked);
  const lockedSelectedObjectIds = selectedObjects.filter((object) => object.locked).map((object) => object.id);
  const unlockedSelectedObjectIds = selectedObjects.filter((object) => !object.locked).map((object) => object.id);
  const unlockedSelection = selectedObjects.length > 0 && selectedObjects.every((object) => !object.locked);
  const canAlign = selectedObjectIds.length >= 2 && hasMovableSelection;
  const canDistribute = selectedObjectIds.length >= 3 && hasMovableSelection;
  const canAutoGroup = findAutoGroupCandidates(project, selectedObjectIds).length > 0;
  const canMirrorAcrossLine = selectedObjectIds.length >= 2 && unlockedSelection;
  const canMoveTogether = selectedObjectIds.length >= 2 && hasMovableSelection;
  const canDock = hasSelection && unlockedSelection;
  const canMoveSelected = hasSelection && unlockedSelection;
  const canMoveLaserToSelection = hasSelection;
  // Resolve VirtualClone chains so clone-backed text/raster/vector
  // objects keep their menu affordances — the backend commands all
  // call ensure_resolved before operating, so the UI must mirror the
  // effective type check instead of looking at the clone wrapper's
  // own data.type.
  const allObjects = project?.objects ?? [];
  const selectionOrderedObjects = orderSelectedObjects(selectedObjectIds, allObjects);
  const effectiveType = (o: typeof selectedObjects[number]) =>
    resolveEffectiveData(o, allObjects)?.type;
  const isEffectiveVectorType = (t: string | undefined) =>
    t === 'vector_path' || t === 'shape' || t === 'polygon' || t === 'star';
  const selectedTextObject = selectedObjects.find((o) => effectiveType(o) === 'text') ?? null;
  const selectedRasterObject = selectedObjects.find((o) => effectiveType(o) === 'raster_image') ?? null;
  const selectedPathObject = selectedObjects.find((o) => isEffectiveVectorType(effectiveType(o))) ?? null;
  const selectedMaskObjects = selectedObjects.filter((o) => isEffectiveVectorType(effectiveType(o)));
  const copyAlongGuideObject = pickLastSelectedVectorGuide(selectedObjectIds, allObjects);
  const canApplyPathToText = unlockedSelection && selectedObjects.length === 2 && Boolean(selectedTextObject && selectedPathObject && selectedTextObject.id !== selectedPathObject.id);
  const canCropImage = unlockedSelection && selectedObjects.length === 2 && Boolean(selectedRasterObject && selectedPathObject && selectedRasterObject.id !== selectedPathObject.id);
  const canApplyMaskToImage = unlockedSelection && Boolean(selectedRasterObject)
    && selectedMaskObjects.length > 0
    && selectedMaskObjects.every((o) =>
      o.id !== selectedRasterObject?.id && isClosedVectorCompatible(o, allObjects)
    );
  // Replace Image swaps the owned raster asset on a concrete
  // RasterImage only; clones don't own the asset so the backend
  // rejects them.
  const canReplaceImage = singleSelectedObject?.data.type === 'raster_image'
    && !singleSelectedObject.locked;
  const canRefreshImage = selCtx.canRefreshImage;
  const canSelectContainedShapes = selCtx.canSelectContainedShapes;
  const canConvertToBitmap = canConvertToBitmapCtx;
  const canCopyAlongPath = selectedObjects.length >= 2
    && Boolean(copyAlongGuideObject)
    && selectedObjects.some((o) => o.id !== copyAlongGuideObject?.id);
  const canJoin = selectedObjectIds.length >= 2 && !booleanPending
    && selectedObjects.every((o) => !o.locked && isEffectiveVectorType(effectiveType(o)));
  const canDeform = unlockedSelection
    && selectedObjects.every((object) => isMeshDeformCompatible(object, allObjects));
  // A galvo has no head to move to a spot.
  const canPositionLaser = workspaceMode === 'run'
    && !galvo
    && sessionState === 'ready'
    && machineStatus?.run_state === 'idle';
  return (
    <div
      ref={menuRef}
      className="no-select flex items-center h-8 bg-bb-bg-alt px-3 gap-1 text-label border-b border-bb-border"
    >
      <span className="mr-2 text-bb-accent font-semibold">{BRAND_MARK} {APP_NAME}</span>

      {/* File menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'file'} onToggle={() => setOpenMenu(openMenu === 'file' ? null : 'file')}>
          {ml("File")}
        </MenuTrigger>
        {openMenu === 'file' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[220px] z-50">
            <MenuItem
              label={ml("New")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_NEW)}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.FILE_NEW, menuCommandDialogs, { source: 'menu' });
              }}
            />
            <MenuItem
              label={ml("Open Another Laser Window")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_LASER_WINDOW)}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.FILE_LASER_WINDOW, menuCommandDialogs, { source: 'menu' });
              }}
            />
            <MenuSubmenu label={ml("Recent Projects")}>
              {recentFiles.length === 0 ? (
                <MenuItem label={ml("No Recent Projects")} disabled onClick={noop} />
              ) : (
                recentFiles.map((file) => (
                  <MenuItem
                    key={file.path}
                    label={file.name || file.path}
                    onClick={() => handleOpenRecent(file.path)}
                  />
                ))
              )}
            </MenuSubmenu>
            <MenuItem
              label={ml("Open")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_OPEN)}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.FILE_OPEN, menuCommandDialogs, { source: 'menu' });
              }}
            />
            <MenuItem
              label={ml("Import")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_IMPORT)}
              disabled={!project}
              onClick={handleImport}
            />
            <MenuItem
              label={ml("Project Notes...")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_NOTES)}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.FILE_NOTES);
              }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Save")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_SAVE)}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.FILE_SAVE, menuCommandDialogs, { source: 'menu' });
              }}
            />
            <MenuItem
              label={ml("Save As")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_SAVE_AS)}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.FILE_SAVE_AS, menuCommandDialogs, { source: 'menu' });
              }}
            />
            <MenuItem
              label={selectedObjectIds.length > 0 ? ml("Export Selection") : ml("Export")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_EXPORT)}
              disabled={!project}
              onClick={handleExportArtwork}
            />
            {machineFileExport && machineFileExport.kind !== 'gcode' && (
              <MenuItem
                label={t(machineFileExport.menuLabelKey)}
                shortcut={shortcutFor(APP_COMMANDS.FILE_SAVE_MACHINE_FILES)}
                disabled={!project || previewState === 'generating'}
                onClick={handleSaveMachineFiles}
              />
            )}
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Print...")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_PRINT)}
              disabled={!project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.FILE_PRINT); }}
            />
          </div>
        )}
      </div>

      {/* Edit menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'edit'} onToggle={() => setOpenMenu(openMenu === 'edit' ? null : 'edit')}>
          {ml("Edit")}
        </MenuTrigger>
        {openMenu === 'edit' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[220px] z-50">
            <MenuItem label={ml("Undo")} shortcut={shortcutFor(APP_COMMANDS.EDIT_UNDO)} disabled={workspaceMode !== 'design' || !canUndo} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_UNDO); }} />
            <MenuItem label={ml("Redo")} shortcut={shortcutFor(APP_COMMANDS.EDIT_REDO)} disabled={workspaceMode !== 'design' || !canRedo} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_REDO); }} />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Cut")}
              shortcut={shortcutFor(APP_COMMANDS.EDIT_CUT)}
              disabled={workspaceMode !== 'design' || !canMutate}
              onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_CUT); }}
            />
            <MenuItem
              label={ml("Copy")}
              shortcut={shortcutFor(APP_COMMANDS.EDIT_COPY)}
              disabled={!hasSelection}
              onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_COPY); }}
            />
            <MenuItem
              label={ml("Paste")}
              shortcut={shortcutFor(APP_COMMANDS.EDIT_PASTE)}
              disabled={workspaceMode !== 'design' || !project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_PASTE); }}
            />
            <MenuItem
              label={ml("Paste in Place")}
              shortcut={shortcutFor(APP_COMMANDS.EDIT_PASTE_IN_PLACE)}
              disabled={workspaceMode !== 'design' || !project || activeTool === 'node' || !hasClipboard}
              onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_PASTE_IN_PLACE); }}
            />
            <MenuItem label={ml("Duplicate")} shortcut={shortcutFor(APP_COMMANDS.EDIT_DUPLICATE)} disabled={workspaceMode !== 'design' || !canMutate} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_DUPLICATE); }} />
            <MenuItem
              label={ml("Delete")}
              shortcut={shortcutFor(APP_COMMANDS.EDIT_DELETE)}
              disabled={workspaceMode !== 'design' || !canMutate}
              onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_DELETE); }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuSubmenu label={ml("Select")} disabled={!project}>
              <MenuItem label={ml("Select All")} shortcut={shortcutFor(APP_COMMANDS.EDIT_SELECT_ALL)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_ALL); }} />
              <MenuItem
                label={ml("Invert Selection")}
                shortcut={shortcutFor(APP_COMMANDS.EDIT_INVERT_SELECTION)}
                disabled={activeTool === 'node'}
                onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_INVERT_SELECTION); }}
              />
              <div className="mx-1 my-1 border-t border-bb-border" />
              <MenuItem label={ml("Select Open Shapes")} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_OPEN_SHAPES); }} />
              <MenuItem label={ml("Select Open Shapes Set to Fill")} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_OPEN_SHAPES_SET_TO_FILL); }} />
              <MenuItem
                label={ml("Select All Shapes in Current Layer")}
                disabled={!selectedLayerId}
                onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_ALL_SHAPES_IN_CURRENT_LAYER); }}
              />
              <MenuItem
                label={ml("Select Contained Shapes")}
                disabled={!canSelectContainedShapes}
                onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_CONTAINED_SHAPES); }}
              />
              <MenuItem
                label={ml("Select Shapes Smaller Than Selected")}
                disabled={!hasSelection}
                onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_SHAPES_SMALLER_THAN_SELECTED); }}
              />
              <MenuSubmenu label={ml("Select Similar")} disabled={!hasSelection}>
                <MenuItem label={ml("Same Layer")} shortcut={shortcutFor(APP_COMMANDS.EDIT_SELECT_SIMILAR_LAYER)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_SIMILAR_LAYER); }} />
                <MenuItem label={ml("Same Type")} shortcut={shortcutFor(APP_COMMANDS.EDIT_SELECT_SIMILAR_TYPE)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_SIMILAR_TYPE); }} />
                <MenuItem label={ml("Same Size")} shortcut={shortcutFor(APP_COMMANDS.EDIT_SELECT_SIMILAR_SIZE)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_SIMILAR_SIZE); }} />
                <MenuItem label={ml("Same Operation")} shortcut={shortcutFor(APP_COMMANDS.EDIT_SELECT_SIMILAR_OPERATION)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_SIMILAR_OPERATION); }} />
                <MenuItem label={ml("Same Circle Diameter")} shortcut={shortcutFor(APP_COMMANDS.EDIT_SELECT_SIMILAR_CIRCLE_DIAMETER)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_SIMILAR_CIRCLE_DIAMETER); }} />
                <MenuItem label={ml("Same Open/Closed State")} shortcut={shortcutFor(APP_COMMANDS.EDIT_SELECT_SIMILAR_OPEN_CLOSED)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_SELECT_SIMILAR_OPEN_CLOSED); }} />
              </MenuSubmenu>
            </MenuSubmenu>
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Convert to Path")}
              shortcut={shortcutFor(APP_COMMANDS.EDIT_CONVERT_TO_PATH)}
              disabled={workspaceMode !== 'design' || !canConvertToPath}
              onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_CONVERT_TO_PATH); }}
            />
            <MenuItem
              label={ml("Convert to Bitmap")}
              shortcut={shortcutFor(APP_COMMANDS.EDIT_CONVERT_TO_BITMAP)}
              disabled={workspaceMode !== 'design' || !canConvertToBitmap}
              onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_CONVERT_TO_BITMAP); }}
            />
            <MenuSubmenu label={ml("Cleanup")} disabled={workspaceMode !== 'design' || !project}>
              <MenuItem label={ml("Close Path")} disabled={!canClosePath} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_CLOSE_PATH); }} />
              <MenuItem label={ml("Close Selected Paths With Tolerance")} disabled={!canClosePath} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_CLOSE_SELECTED_PATHS_WITH_TOLERANCE); }} />
              <MenuItem label={ml("Auto-Join Selected Shapes")} shortcut={shortcutFor(APP_COMMANDS.EDIT_AUTO_JOIN_SELECTED_SHAPES)} disabled={!canClosePath} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_AUTO_JOIN_SELECTED_SHAPES); }} />
              <MenuItem label={ml("Close & Join")} disabled={!canJoin} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_CLOSE_AND_JOIN); }} />
              <MenuItem label={ml("Optimize Selected Shapes")} shortcut={shortcutFor(APP_COMMANDS.EDIT_OPTIMIZE_SELECTED_SHAPES)} disabled={!canClosePath} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_OPTIMIZE_SELECTED_SHAPES); }} />
              <MenuItem label={ml("Delete Duplicates")} shortcut={shortcutFor(APP_COMMANDS.EDIT_DELETE_DUPLICATES)} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_DELETE_DUPLICATES); }} />
            </MenuSubmenu>
            <MenuSubmenu label={ml("Image Options")} disabled={workspaceMode !== 'design' || !canReplaceImage}>
              <MenuItem label={ml("Refresh Image")} disabled={!canRefreshImage} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_IMAGE_REFRESH); }} />
              <MenuItem label={ml("Replace Image")} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_IMAGE_REPLACE); }} />
              <MenuItem label={ml("Replace Image to Fit")} onClick={() => { void handleAppCommand(APP_COMMANDS.EDIT_IMAGE_REPLACE_TO_FIT); }} />
            </MenuSubmenu>
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Settings")}
              onClick={() => {
                setOpenMenu(null);
                setShowSettingsDialog(true);
              }}
            />
          </div>
        )}
      </div>

      {/* View menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'view'} onToggle={() => setOpenMenu(openMenu === 'view' ? null : 'view')}>
          {ml("View")}
        </MenuTrigger>
        {openMenu === 'view' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[340px] z-50">
            <MenuItem
              label={ml("Zoom In")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_ZOOM_IN)}
              onClick={() => {
                setOpenMenu(null);
                zoomIn();
              }}
            />
            <MenuItem
              label={ml("Zoom Out")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_ZOOM_OUT)}
              onClick={() => {
                setOpenMenu(null);
                zoomOut();
              }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuCheckItem
              label={ml("Grid")}
              shortcut={shortcutFor(APP_COMMANDS.VIEW_TOGGLE_GRID)}
              checked={gridVisible}
              onClick={() => {
                setOpenMenu(null);
                toggleGrid();
              }}
            />
            <MenuCheckItem
              label={ml("Snap to Grid")}
              shortcut={shortcutFor(APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_GRID)}
              checked={snapToGrid}
              onClick={() => {
                setOpenMenu(null);
                toggleSnap();
              }}
            />
            <MenuCheckItem
              label={ml("Snap to Objects")}
              shortcut={shortcutFor(APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_OBJECTS)}
              checked={snapToObjects}
              onClick={() => {
                setOpenMenu(null);
                toggleSnapToObjects();
              }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuCheckItem
              label={ml("Preview")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_PREVIEW)}
              checked={previewWindowOpen}
              onClick={() => {
                setOpenMenu(null);
                togglePreview();
              }}
            />
            <MenuItem
              label={ml("Refresh Preview")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_REFRESH_PREVIEW)}
              disabled={!previewWindowOpen && previewState === 'idle'}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_REFRESH_PREVIEW);
              }}
            />
            <MenuCheckItem
              label={ml("Side Panels")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_SIDE_PANELS)}
              checked={sidePanelsVisible}
              onClick={() => {
                setOpenMenu(null);
                toggleSidePanels();
              }}
            />
          </div>
        )}
      </div>

      {/* Tools menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'tools'} onToggle={() => setOpenMenu(openMenu === 'tools' ? null : 'tools')}>
          {ml("Tools")}
        </MenuTrigger>
        {openMenu === 'tools' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[240px] z-50">
            <MenuItem
              label={ml("Select")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_SELECT)}
              disabled={!project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_SELECT); }}
            />
            <MenuItem
              label={ml("Draw Lines")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_LINE)}
              disabled={workspaceMode !== 'design' || !project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_LINE); }}
            />
            <MenuSubmenu label={ml("Draw Shape")} disabled={workspaceMode !== 'design' || !project}>
              <MenuItem label={ml("Rectangle")} shortcut={shortcutFor(APP_COMMANDS.TOOLS_RECTANGLE)} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_RECTANGLE); }} />
              <MenuItem label={ml("Ellipse")} shortcut={shortcutFor(APP_COMMANDS.TOOLS_ELLIPSE)} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_ELLIPSE); }} />
              <MenuItem label={ml("Triangle")} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_TRIANGLE); }} />
              <MenuItem label={ml("Pentagon")} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_PENTAGON); }} />
              <MenuItem label={ml("Polygon")} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_POLYGON); }} />
              <MenuItem label={ml("Octagon")} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_OCTAGON); }} />
              <MenuItem label={ml("Star")} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_STAR); }} />
              <MenuItem label={ml("Dual Star")} onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_DUAL_STAR); }} />
            </MenuSubmenu>
            <MenuItem
              label={ml("Edit Nodes")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_NODE)}
              disabled={workspaceMode !== 'design' || !project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_NODE); }}
            />
            <MenuItem
              label={ml("Trim Shapes")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_TRIM)}
              disabled={workspaceMode !== 'design' || !project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_TRIM); }}
            />
            <MenuItem
              label={ml("Add Tabs")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_TABS)}
              disabled={workspaceMode !== 'design' || !project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_TABS); }}
            />
            <MenuItem
              label={ml("Edit Text")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_TEXT)}
              disabled={workspaceMode !== 'design' || !project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_TEXT); }}
            />
            <MenuItem
              label={ml("Measure")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_MEASURE)}
              disabled={!project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_MEASURE); }}
            />
            <MenuItem
              label={ml("Personalize Text...")}
              disabled={![...getAppCommandState().items].reverse().find((item) => item.id === APP_COMMANDS.TOOLS_PERSONALIZE_TEXT)?.enabled}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_PERSONALIZE_TEXT); }}
            />
            <MenuItem
              label={ml("Create Bar Code")}
              disabled={workspaceMode !== 'design' || !project}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_BARCODE); }}
            />
            <MenuItem
              label={ml("Offset Shapes")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_OFFSET)}
              disabled={workspaceMode !== 'design' || !unlockedSelection}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_OFFSET); }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuSubmenu label={ml("Boolean Operations")} disabled={workspaceMode !== 'design'}>
              <MenuItem
                label={ml("Weld Shapes")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_BOOLEAN_WELD)}
                disabled={!selCtx.canWeld || booleanPending}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_BOOLEAN_WELD); }}
              />
              <MenuItem
                label={ml("Boolean Union")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_BOOLEAN_UNION)}
                disabled={!selCtx.canWeld || booleanPending}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_BOOLEAN_UNION); }}
              />
              <MenuItem
                label={ml("Boolean Subtract")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_BOOLEAN_SUBTRACT)}
                disabled={!selCtx.canWeld || booleanPending}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_BOOLEAN_SUBTRACT); }}
              />
              <MenuItem
                label={ml("Boolean Intersection")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_BOOLEAN_INTERSECTION)}
                disabled={!selCtx.canWeld || booleanPending}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_BOOLEAN_INTERSECTION); }}
              />
              <MenuItem
                label={ml("Boolean Assistant")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_BOOLEAN_ASSISTANT)}
                disabled={!canBoolean}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_BOOLEAN_ASSISTANT); }}
              />
              <MenuItem
                label={ml("Cut Shapes")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_CUT_SHAPES)}
                disabled={!canJoin}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_CUT_SHAPES); }}
              />
            </MenuSubmenu>
            <MenuItem
              label={ml("Apply Path to Text")}
              disabled={workspaceMode !== 'design' || !canApplyPathToText}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_APPLY_PATH_TO_TEXT); }}
            />
            <MenuSubmenu label={ml("Image Options")} disabled={workspaceMode !== 'design'}>
              <MenuItem
                label={ml("Adjust Image")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_ADJUST_IMAGE)}
                disabled={!canReplaceImage}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_ADJUST_IMAGE); }}
              />
              <MenuItem
                label={ml("Trace Image")}
                shortcut={shortcutFor(APP_COMMANDS.TOOLS_TRACE_IMAGE)}
                disabled={!canReplaceImage}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_TRACE_IMAGE); }}
              />
              <MenuItem
                label={ml("Apply Mask to Image")}
                disabled={!canApplyMaskToImage}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_APPLY_MASK_TO_IMAGE); }}
              />
              <MenuItem
                label={ml("Crop Image")}
                disabled={!canCropImage}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_CROP_IMAGE); }}
              />
            </MenuSubmenu>
            <MenuSubmenu label={ml("Transform")} disabled={workspaceMode !== 'design'}>
              <MenuItem
                label={ml("Warp Selection (4 Points)")}
                disabled={!canDeform}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_WARP_SELECTION); }}
              />
              <MenuItem
                label={ml("Deform Selection (16 Points)")}
                disabled={!canDeform}
                onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_DEFORM_SELECTION); }}
              />
            </MenuSubmenu>
          </div>
        )}
      </div>

      {/* Arrange menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'arrange'} onToggle={() => setOpenMenu(openMenu === 'arrange' ? null : 'arrange')}>
          {ml("Arrange")}
        </MenuTrigger>
        {openMenu === 'arrange' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[340px] z-50">
            <MenuItem label={ml("Group")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_GROUP)} disabled={workspaceMode !== 'design' || !canGroup} onClick={handleGroup} />
            <MenuItem label={ml("Ungroup")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_UNGROUP)} disabled={workspaceMode !== 'design' || !canUngroup} onClick={handleUngroup} />
            <MenuItem label={ml("Auto-Group")} disabled={workspaceMode !== 'design' || !unlockedSelection || !canAutoGroup} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_AUTO_GROUP); }} />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuSubmenu label={ml("Transform")} disabled={workspaceMode !== 'design'}>
              <MenuItem label={ml("Flip Horizontal")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_FLIP_HORIZONTAL)} disabled={!unlockedSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_FLIP_HORIZONTAL); }} />
              <MenuItem label={ml("Flip Vertical")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_FLIP_VERTICAL)} disabled={!unlockedSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_FLIP_VERTICAL); }} />
              <MenuItem
                label={ml("Mirror Across Line")}
                shortcut={shortcutFor(APP_COMMANDS.ARRANGE_MIRROR_ACROSS_LINE)}
                disabled={!canMirrorAcrossLine}
                onClick={() => { void handleMirrorAcrossLine(); }}
              />
              <MenuItem label={ml("Rotate 90° Clockwise")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ROTATE_CW)} disabled={!unlockedSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_ROTATE_CW); }} />
              <MenuItem label={ml("Rotate 90° Counter-Clockwise")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ROTATE_CCW)} disabled={!unlockedSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_ROTATE_CCW); }} />
              <MenuItem label={ml("Two-Point Rotate / Scale")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_TWO_POINT_ROTATE_SCALE)} disabled={!unlockedSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_TWO_POINT_ROTATE_SCALE); }} />
            </MenuSubmenu>
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuSubmenu label={ml("Align")} disabled={workspaceMode !== 'design'}>
              <MenuItem label={ml("Align Centers")} disabled={!canAlign} onClick={() => handleAlign('centers_xy')} />
              <MenuItem label={ml("Align Vertical Centers")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ALIGN_CENTER_VERTICAL)} disabled={!canAlign} onClick={() => handleAlign('centers_v')} />
              <MenuItem label={ml("Align Horizontal Centers")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ALIGN_CENTER_HORIZONTAL)} disabled={!canAlign} onClick={() => handleAlign('centers_h')} />
              <MenuItem label={ml("Align Left")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ALIGN_LEFT)} disabled={!canAlign} onClick={() => handleAlign('left')} />
              <MenuItem label={ml("Align Right")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ALIGN_RIGHT)} disabled={!canAlign} onClick={() => handleAlign('right')} />
              <MenuItem label={ml("Align Bottom")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ALIGN_BOTTOM)} disabled={!canAlign} onClick={() => handleAlign('bottom')} />
              <MenuItem label={ml("Align Top")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_ALIGN_TOP)} disabled={!canAlign} onClick={() => handleAlign('top')} />
            </MenuSubmenu>
            <MenuSubmenu label={ml("Distribute")} disabled={workspaceMode !== 'design'}>
              <MenuItem label={ml("Distribute V-Spaced")} disabled={!canDistribute} onClick={() => handleDistribute('v_spaced')} />
              <MenuItem label={ml("Distribute V-Centered")} disabled={!canDistribute} onClick={() => handleDistribute('v_centered')} />
              <MenuItem label={ml("Distribute H-Spaced")} disabled={!canDistribute} onClick={() => handleDistribute('h_spaced')} />
              <MenuItem label={ml("Distribute H-Centered")} disabled={!canDistribute} onClick={() => handleDistribute('h_centered')} />
              <MenuItem label={ml("Move H Together")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_MOVE_H_TOGETHER)} disabled={!canMoveTogether} onClick={() => { void handleMoveTogether('horizontal'); }} />
              <MenuItem label={ml("Move V Together")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_MOVE_V_TOGETHER)} disabled={!canMoveTogether} onClick={() => { void handleMoveTogether('vertical'); }} />
            </MenuSubmenu>
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem label={ml("Nest Selected")} disabled={workspaceMode !== 'design' || !unlockedSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_NEST_SELECTED); }} />
            <MenuSubmenu label={ml("Dock")} disabled={workspaceMode !== 'design' || !canDock}>
              <MenuItem label={ml("Dock Left")} disabled={!canDock} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_DOCK_LEFT); }} />
              <MenuItem label={ml("Dock Right")} disabled={!canDock} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_DOCK_RIGHT); }} />
              <MenuItem label={ml("Dock Up")} disabled={!canDock} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_DOCK_UP); }} />
              <MenuItem label={ml("Dock Down")} disabled={!canDock} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_DOCK_DOWN); }} />
            </MenuSubmenu>
            <MenuSubmenu label={ml("Move Selected Objects")} disabled={workspaceMode !== 'design' || !canMoveSelected}>
              <MenuItem label={ml("Move to Laser Position")} disabled={!canMoveSelected || !hasLaserPosition} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_LASER_POSITION); }} />
              <MenuItem label={ml("Move to Page Center")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_MOVE_TO_PAGE_CENTER)} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_PAGE_CENTER); }} />
              <MenuItem label={ml("Move to Upper Left")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_LEFT); }} />
              <MenuItem label={ml("Move to Upper Right")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_RIGHT); }} />
              <MenuItem label={ml("Move to Lower Left")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_LEFT); }} />
              <MenuItem label={ml("Move to Lower Right")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_RIGHT); }} />
              <MenuItem label={ml("Move to Left")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_LEFT); }} />
              <MenuItem label={ml("Move to Right")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_RIGHT); }} />
              <MenuItem label={ml("Move to Top")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_TOP); }} />
              <MenuItem label={ml("Move to Bottom")} disabled={!canMoveSelected} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_TO_BOTTOM); }} />
            </MenuSubmenu>
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Grid Array")}
              disabled={workspaceMode !== 'design' || !unlockedSelection}
              onClick={() => {
                setOpenMenu(null);
                useUiStore.getState().openModifierProperties(MODIFIER_GRID_ARRAY, selectedObjectIds);
              }}
            />
            <MenuItem
              label={ml("Circular Array")}
              disabled={workspaceMode !== 'design' || !unlockedSelection}
              onClick={() => {
                setOpenMenu(null);
                useUiStore.getState().openModifierProperties(MODIFIER_CIRCULAR_ARRAY, selectedObjectIds);
              }}
            />
            <MenuItem
              label={ml("Copy Along Path")}
              disabled={workspaceMode !== 'design' || !unlockedSelection || !canCopyAlongPath}
              onClick={handleCopyAlongPath}
            />
            <MenuItem
              label={ml("Break Apart")}
              shortcut={shortcutFor(APP_COMMANDS.ARRANGE_BREAK_APART)}
              disabled={workspaceMode !== 'design' || !canBreakApart}
              onClick={() => { setOpenMenu(null); void breakApart(selectedObjectIds[0]); }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuSubmenu label={ml("Push in Draw Order")} disabled={workspaceMode !== 'design'}>
              <MenuItem label={ml("Bring Forward")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_FORWARD)} disabled={selectedObjectIds.length !== 1 || !unlockedSelection} onClick={() => { setOpenMenu(null); void pushDrawOrder(selectedObjectIds[0], 'forward'); }} />
              <MenuItem label={ml("Send Backward")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_BACKWARD)} disabled={selectedObjectIds.length !== 1 || !unlockedSelection} onClick={() => { setOpenMenu(null); void pushDrawOrder(selectedObjectIds[0], 'backward'); }} />
              <MenuItem label={ml("Bring to Front")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_FRONT)} disabled={selectedObjectIds.length !== 1 || !unlockedSelection} onClick={() => { setOpenMenu(null); void pushDrawOrder(selectedObjectIds[0], 'front'); }} />
              <MenuItem label={ml("Send to Back")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_BACK)} disabled={selectedObjectIds.length !== 1 || !unlockedSelection} onClick={() => { setOpenMenu(null); void pushDrawOrder(selectedObjectIds[0], 'back'); }} />
            </MenuSubmenu>
            <MenuItem
              label={ml("Lock Selected Shapes")}
              disabled={workspaceMode !== 'design' || unlockedSelectedObjectIds.length === 0}
              onClick={() => { setOpenMenu(null); void lockObjects(unlockedSelectedObjectIds); }}
            />
            <MenuItem
              label={ml("Unlock Selected Shapes")}
              disabled={workspaceMode !== 'design' || lockedSelectedObjectIds.length === 0}
              onClick={() => { setOpenMenu(null); void unlockObjects(lockedSelectedObjectIds); }}
            />
          </div>
        )}
      </div>

      {/* Machine menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'machine'} onToggle={() => setOpenMenu(openMenu === 'machine' ? null : 'machine')}>
          {ml("Machine")}
        </MenuTrigger>
        {openMenu === 'machine' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[180px] z-50">
            <MenuItem
              label={ml("Connect...")}
              disabled={isAnyConnection}
              onClick={handleConnect}
            />
            <MenuItem
              label={ml("Disconnect")}
              disabled={!isConnected}
              onClick={handleDisconnect}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            {!galvo && (<>
            <MenuItem
              label={ml("Home")}
              disabled={!canHome}
              onClick={handleHome}
            />
            <MenuItem
              label={ml("Unlock")}
              disabled={!canUnlock}
              onClick={handleUnlock}
            />
            <MenuItem
              label={ml("Set Origin")}
              disabled={!canHome || !project}
              onClick={handleSetOrigin}
            />
            </>)}
            <MenuItem
              label={ml("Emergency Stop")}
              disabled={!isAnyConnection}
              onClick={handleEmergencyStop}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Run Preflight")}
              disabled={!canRunPreflight}
              onClick={handleRunPreflight}
            />
            <MenuItem
              label={ml("Start Job")}
              disabled={!canStartJob}
              onClick={handleStartJob}
            />
            {pauseAvailable && (<>
            <MenuItem
              label={ml("Pause Job")}
              disabled={!canPauseJob}
              onClick={handlePauseJob}
            />
            <MenuItem
              label={ml("Resume Job")}
              disabled={!canResumeJob}
              onClick={handleResumeJob}
            />
            </>)}
            <MenuItem
              label={ml("Cancel Job")}
              disabled={!canCancelJob}
              onClick={handleCancelJob}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("Machine Profiles...")}
              onClick={handleProfiles}
            />
            <MenuItem
              label={ml("Device Settings...")}
              onClick={handleDeviceSettings}
            />
          </div>
        )}
      </div>

      {/* Laser Tools menu (M3 quality-test workflows) */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'laserTools'} onToggle={() => setOpenMenu(openMenu === 'laserTools' ? null : 'laserTools')}>
          {ml("Laser Tools")}
        </MenuTrigger>
        {openMenu === 'laserTools' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[180px] z-50">
            {!galvo && (<>
            <MenuItem
              label={ml("Position Laser")}
              shortcut={shortcutFor(APP_COMMANDS.TOOLS_POSITION_LASER)}
              disabled={!project || !canPositionLaser}
              onClick={() => { void handleAppCommand(APP_COMMANDS.TOOLS_POSITION_LASER); }}
            />
            <MenuSubmenu label={ml("Move Laser to Selection")} disabled={!canPositionLaser || !canMoveLaserToSelection}>
              <MenuItem label={ml("Move Laser to Selection Center")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_CENTER); }} />
              <MenuItem label={ml("Move Laser to Upper Left of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_LEFT); }} />
              <MenuItem label={ml("Move Laser to Upper Right of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_RIGHT); }} />
              <MenuItem label={ml("Move Laser to Lower Left of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_LEFT); }} />
              <MenuItem label={ml("Move Laser to Lower Right of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_RIGHT); }} />
              <MenuItem label={ml("Move Laser to Left of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LEFT); }} />
              <MenuItem label={ml("Move Laser to Right of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_RIGHT); }} />
              <MenuItem label={ml("Move Laser to Top of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_TOP); }} />
              <MenuItem label={ml("Move Laser to Bottom of Selection")} disabled={!canMoveLaserToSelection} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_BOTTOM); }} />
            </MenuSubmenu>
            <MenuSubmenu label={ml("Jog Laser")} disabled={!canPositionLaser}>
              <MenuItem label={ml("Jog Laser Left")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_JOG_LASER_LEFT)} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_JOG_LASER_LEFT); }} />
              <MenuItem label={ml("Jog Laser Right")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_JOG_LASER_RIGHT)} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_JOG_LASER_RIGHT); }} />
              <MenuItem label={ml("Jog Laser Up")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_JOG_LASER_UP)} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_JOG_LASER_UP); }} />
              <MenuItem label={ml("Jog Laser Down")} shortcut={shortcutFor(APP_COMMANDS.ARRANGE_JOG_LASER_DOWN)} onClick={() => { void handleAppCommand(APP_COMMANDS.ARRANGE_JOG_LASER_DOWN); }} />
            </MenuSubmenu>
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={machineFileExport && machineFileExport.kind !== 'gcode'
                ? t(machineFileExport.menuLabelKey)
                : ml("Save Machine Files")}
              shortcut={shortcutFor(APP_COMMANDS.FILE_SAVE_MACHINE_FILES)}
              disabled={!project || previewState === 'generating'}
              onClick={handleSaveMachineFiles}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            </>)}
            <MenuItem
              label={ml("Material Test...")}
              onClick={() => {
                setOpenMenu(null);
                setShowMaterialTestDialog(true);
              }}
            />
            {focusTest && (<>
            <MenuItem
              label={ml("Focus Test...")}
              onClick={() => {
                setOpenMenu(null);
                setShowFocusTestDialog(true);
              }}
            />
            </>)}
            <MenuItem
              label={ml("Interval Test...")}
              onClick={() => {
                setOpenMenu(null);
                setShowIntervalTestDialog(true);
              }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            {!galvo && (
              <MenuItem
                label={ml("Print & Cut...")}
                disabled={!project}
                onClick={() => {
                  setOpenMenu(null);
                  setShowPrintAndCutDialog(true);
                }}
              />
            )}
            <MenuItem
              label={ml("Pin-Point Positioning...")}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                setShowPinPointDialog(true);
              }}
            />
          </div>
        )}
      </div>

      {/* Window menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'window'} onToggle={() => setOpenMenu(openMenu === 'window' ? null : 'window')}>
          {ml("Window")}
        </MenuTrigger>
        {openMenu === 'window' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[260px] z-50">
            <MenuItem
              label={ml("Reset to Default Layout")}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_RESET_LAYOUT);
              }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuCheckItem
              label={ml("Preview")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_PREVIEW)}
              checked={previewWindowOpen}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_PREVIEW);
              }}
            />
            <MenuItem
              label={ml("Refresh Preview")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_REFRESH_PREVIEW)}
              disabled={!project || previewState === 'generating'}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_REFRESH_PREVIEW);
              }}
            />
            <MenuItem
              label={ml("Zoom to Page")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_ZOOM_TO_PAGE)}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_ZOOM_TO_PAGE);
              }}
            />
            <MenuItem
              label={ml("Zoom In")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_ZOOM_IN)}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_ZOOM_IN);
              }}
            />
            <MenuItem
              label={ml("Zoom Out")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_ZOOM_OUT)}
              disabled={!project}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_ZOOM_OUT);
              }}
            />
            <MenuItem
              label={ml("Frame Selection")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_FRAME_SELECTION)}
              disabled={selectedObjectIds.length === 0}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_FRAME_SELECTION);
              }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuSubmenu label={ml("Artwork Display")}>
              {WINDOW_ARTWORK_DISPLAY_ITEMS.map((item) => (
                <MenuCheckItem
                  key={item.commandId}
                  label={mlDynamic(item.label)}
                  checked={artworkDisplayMode === item.mode}
                  onClick={() => {
                    setOpenMenu(null);
                    void executeAppCommand(item.commandId);
                  }}
                />
              ))}
              <div className="mx-1 my-1 border-t border-bb-border" />
              <MenuCheckItem
                label={ml("Smooth Edges")}
                checked={smoothEdges}
                onClick={() => {
                  setOpenMenu(null);
                  void executeAppCommand(APP_COMMANDS.WINDOW_SMOOTH_EDGES);
                }}
              />
              <MenuItem
                label={ml("Toggle Operation / Wireframe")}
                shortcut={shortcutFor(APP_COMMANDS.WINDOW_TOGGLE_OPERATION_WIREFRAME)}
                onClick={() => {
                  setOpenMenu(null);
                  void executeAppCommand(APP_COMMANDS.WINDOW_TOGGLE_OPERATION_WIREFRAME);
                }}
              />
            </MenuSubmenu>
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuCheckItem
              label={ml("Toggle Side Panels")}
              shortcut={shortcutFor(APP_COMMANDS.WINDOW_SIDE_PANELS)}
              checked={sidePanelsVisible}
              onClick={() => {
                setOpenMenu(null);
                void executeAppCommand(APP_COMMANDS.WINDOW_SIDE_PANELS);
              }}
            />
            <MenuSubmenu label={ml("Panels")}>
              {WINDOW_PANEL_NAVIGATION_ITEMS.map((item) => (
                <MenuItem
                  key={item.commandId}
                  label={mlDynamic(item.label)}
                  shortcut={shortcutFor(item.commandId)}
                  onClick={() => {
                    setOpenMenu(null);
                    void executeAppCommand(item.commandId);
                  }}
                />
              ))}
              <div className="mx-1 my-1 border-t border-bb-border" />
              {WINDOW_PANEL_MENU_ITEMS.filter((item) => !panelUnusedByMachine(item.panelId, galvo)).map((item) => (
                <MenuCheckItem
                  key={item.commandId}
                  label={mlDynamic(item.label)}
                  checked={!hiddenPanelIds.includes(item.panelId)}
                  onClick={() => {
                    setOpenMenu(null);
                    void executeAppCommand(item.commandId);
                  }}
                />
              ))}
            </MenuSubmenu>
            <MenuSubmenu label={ml("Toolbar")}>
              {WINDOW_TOOLBAR_MENU_ITEMS.map((item) => (
                <MenuCheckItem
                  key={item.commandId}
                  label={mlDynamic(item.label)}
                  checked={toolbarVisibility[item.toolbarId]}
                  onClick={() => {
                    setOpenMenu(null);
                    void executeAppCommand(item.commandId);
                  }}
                />
              ))}
            </MenuSubmenu>
          </div>
        )}
      </div>

      {/* Language menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'language'} onToggle={() => setOpenMenu(openMenu === 'language' ? null : 'language')}>
          {t('menus.language.label')}
        </MenuTrigger>
        {openMenu === 'language' && (
          <div className="absolute top-full left-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[260px] max-h-[80vh] overflow-y-auto z-50">
            {SUPPORTED_LOCALES.map((code) => (
              <MenuCheckItem
                key={code}
                label={getLocaleDisplayName(code)}
                checked={displayLanguage === code}
                onClick={() => {
                  saveSettingsOrNotify({ display_language: code });
                  setOpenMenu(null);
                }}
              />
            ))}
            {((import.meta as ImportMeta & { env?: { DEV?: boolean } }).env?.DEV) && (
              <>
                <div className="mx-1 my-1 border-t border-bb-border" />
                <MenuCheckItem
                  label={ml("en-XA (Pseudo-locale)")}
                  checked={i18n.language === 'en-XA'}
                  onClick={() => {
                    void i18n.changeLanguage('en-XA');
                    setOpenMenu(null);
                  }}
                />
              </>
            )}
          </div>
        )}
      </div>

      {/* Help menu */}
      <div className="relative">
        <MenuTrigger open={openMenu === 'help'} onToggle={() => setOpenMenu(openMenu === 'help' ? null : 'help')}>
          {ml("Help")}
        </MenuTrigger>
        {openMenu === 'help' && (
          <div className="absolute top-full right-0 mt-0.5 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[180px] w-max max-w-[calc(100vw-1rem)] z-50">
            <MenuItem
              label={ml("Quick Help")}
              shortcut={shortcutFor(APP_COMMANDS.HELP_QUICK_HELP)}
              onClick={() => {
                setOpenMenu(null);
                void runMenuAsync(() => appService.openExternalUrl(QUICK_HELP_DOCS_URL));
              }}
            />
            <MenuItem
              label={ml("Tutorials & Practice Files")}
              onClick={() => { void handleAppCommand(APP_COMMANDS.HELP_TUTORIALS); }}
            />
            {testCenter && <MenuItem
              label={testCenter.title}
              onClick={() => {
                setOpenMenu(null);
                testCenter?.open();
              }}
            />}
            <MenuItem
              label={ml("Report a Bug...")}
              onClick={() => {
                setOpenMenu(null);
                openFeedbackReport({
                  kind: 'bug',
                  sourceContext: { source: 'help_menu', correlation_ts: new Date().toISOString() },
                });
              }}
            />
            <MenuItem
              label={ml("Check for Updates...")}
              onClick={() => {
                setOpenMenu(null);
                void checkForUpdates('manual');
              }}
            />
            <div className="mx-1 my-1 border-t border-bb-border" />
            <MenuItem
              label={ml("About Beam Bench...")}
              onClick={() => {
                setOpenMenu(null);
                setShowAboutDialog(true);
              }}
            />
          </div>
        )}
      </div>

      {showProfileDialog && (
        <MachineProfileDialog
          onClose={() => setShowProfileDialog(false)}
          onConnect={(target) => { setSetupTarget(target); setShowDeviceSettingsDialog(true); }}
        />
      )}

      {showDeviceSettingsDialog && (
        <DeviceSettingsDialog initialSetup={setupTarget} onClose={() => { setSetupTarget(undefined); setShowDeviceSettingsDialog(false); }} />
      )}

      {showSettingsDialog && (
        <SettingsDialog onClose={() => setShowSettingsDialog(false)} />
      )}

      {showAboutDialog && (
        <AboutDialog onClose={() => setShowAboutDialog(false)} />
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

      {booleanAssistantObjectIds && (
        <BooleanAssistantDialog
          objectIds={booleanAssistantObjectIds}
          onClose={() => setBooleanAssistantObjectIds(null)}
        />
      )}

      {traceDialogObjectId && (
        <TraceImageDialog objectId={traceDialogObjectId} onClose={() => setTraceDialogObjectId(null)} />
      )}

      {adjustDialogObjectId && (
        <AdjustImageDialog objectId={adjustDialogObjectId} onClose={() => setAdjustDialogObjectId(null)} />
      )}

      {barcodeDialogLayerId && (
        <BarcodeDialog
          layerId={barcodeDialogLayerId}
          onClose={() => setBarcodeDialogLayerId(null)}
        />
      )}

      {showMaterialTestDialog && (
        <MaterialTestDialog onClose={() => setShowMaterialTestDialog(false)} />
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
      {showPrintDialog && (
        <PrintDialog onClose={() => setShowPrintDialog(false)} />
      )}
    </div>
  );
}

/** A menu bar title: opens and closes its menu (menu bar semantics, so no shared Button). */
function MenuTrigger({ open, onToggle, children }: { open: boolean; onToggle: () => void; children: ReactNode }) {
  return (
    <button className={menuTriggerClass(open)} onClick={onToggle}>
      {children}
    </button>
  );
}

function menuTriggerClass(open: boolean): string {
  return `h-6 rounded-[6px] px-2 transition-colors ${
    open ? 'bg-bb-hover text-bb-text' : 'text-bb-text-soft hover:bg-bb-hover hover:text-bb-text'
  }`;
}

function menuItemClass(disabled: boolean | undefined): string {
  return `w-full h-7 whitespace-nowrap text-left px-2 rounded-bb-control text-label flex items-center justify-between ${
    disabled
      ? 'text-bb-text-dim cursor-default'
      : 'text-bb-text hover:bg-bb-hover'
  }`;
}

function MenuShortcut({ spec }: { spec: string }) {
  return <span className="ml-4 text-hint text-bb-text-muted">{formatHotkeyLabel(spec, isMacPlatform())}</span>;
}

function MenuSubmenu({
  label,
  disabled,
  children,
}: {
  label: string;
  disabled?: boolean;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const [pinned, setPinned] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const submenuRef = useRef<HTMLDivElement>(null);
  const closeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const clearCloseTimer = () => {
    if (closeTimerRef.current) {
      clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  };

  const openSubmenu = (pin = false) => {
    clearCloseTimer();
    if (disabled) return;
    setOpen(true);
    if (pin) setPinned(true);
  };

  const closeSubmenu = () => {
    clearCloseTimer();
    setOpen(false);
    setPinned(false);
  };

  const scheduleClose = () => {
    clearCloseTimer();
    if (pinned) return;
    closeTimerRef.current = setTimeout(() => {
      setOpen(false);
    }, 180);
  };

  const focusFirstSubmenuItem = () => {
    window.setTimeout(() => {
      submenuRef.current?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus();
    });
  };

  const handleButtonClick = (event: ReactMouseEvent<HTMLButtonElement>) => {
    event.preventDefault();
    if (disabled) return;
    if (open && pinned) {
      closeSubmenu();
    } else {
      openSubmenu(true);
    }
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement | HTMLButtonElement>) => {
    if (disabled) return;
    if (event.key === 'Escape' || event.key === 'ArrowLeft') {
      event.preventDefault();
      closeSubmenu();
      buttonRef.current?.focus();
      return;
    }
    if (event.key === 'Enter' || event.key === ' ' || event.key === 'ArrowRight') {
      event.preventDefault();
      openSubmenu(true);
      focusFirstSubmenuItem();
    }
  };

  const handleBlur = (event: ReactFocusEvent<HTMLDivElement>) => {
    if (!rootRef.current?.contains(event.relatedTarget as Node | null)) {
      closeSubmenu();
    }
  };

  useEffect(() => () => {
    if (closeTimerRef.current) {
      clearTimeout(closeTimerRef.current);
    }
  }, []);

  return (
    <div
      ref={rootRef}
      className="relative"
      onMouseEnter={() => openSubmenu(false)}
      onMouseLeave={scheduleClose}
      onBlur={handleBlur}
      onKeyDown={handleKeyDown}
    >
      <button ref={buttonRef} type="button" aria-haspopup="menu" aria-expanded={open}
        className={menuItemClass(disabled)}
        onClick={handleButtonClick}
        disabled={disabled}
      >
        <span>{label}</span>
        <span className="ml-4 text-hint text-bb-text-muted">&#8250;</span>
      </button>
      {!disabled && (
        <div
          ref={submenuRef}
          role="menu"
          aria-hidden={!open}
          className={`absolute left-full top-0 rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover min-w-[300px] z-50 ${
            open ? 'block' : 'hidden'
          }`}
          onMouseEnter={() => openSubmenu(false)}
        >
          {children}
        </div>
      )}
    </div>
  );
}

function MenuItem({
  label,
  shortcut,
  disabled,
  onClick,
}: {
  label: string;
  shortcut?: string;
  disabled?: boolean;
  onClick: (event?: ReactMouseEvent<HTMLButtonElement>) => void;
}) {
  return (
    <button className={menuItemClass(disabled)} onClick={disabled ? undefined : onClick} disabled={disabled}>
      <span>{label}</span>
      {shortcut && <MenuShortcut spec={shortcut} />}
    </button>
  );
}

function MenuCheckItem({
  label,
  shortcut,
  checked,
  disabled,
  onClick,
}: {
  label: string;
  shortcut?: string;
  checked: boolean;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button className={menuItemClass(disabled)} onClick={disabled ? undefined : onClick}
      disabled={disabled}>
      <span>
        <span className="inline-block w-4 text-center">{checked ? CHECK_MARK : ''}</span>
        {label}
      </span>
      {shortcut && <MenuShortcut spec={shortcut} />}
    </button>
  );
}
