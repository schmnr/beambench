import { isUserCancel } from '../../utils/userCancel';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { appService, type KeptSettingsCopy } from '../../services/appService';
import { wrapBackendError } from '../../i18n/errors';
import { NumberStepper } from '../shared/NumberStepper';
import { mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import type { AppSettings, ArtworkDisplayMode, UiTheme } from '../../types/commands';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { Download, FileInput, FolderOpen, History, Keyboard, Monitor, RotateCcw, Ruler, Save, Settings2, Upload, UserRound } from 'lucide-react';
import { CraftgineerPanel } from '../panels/CraftgineerPanel';
import type { CustomHotkeys } from '../../commands/commandRegistry';
import { HotkeySettingsPanel } from './HotkeySettingsPanel';
import {
  DialogButton,
  DialogFooter,
  DialogNotice,
  DialogSectionHeader,
  DialogTabs,
  DIALOG_TAB_ORIENTATION,
  DIALOG_TONE,
  dialogControlClassName,
} from '../shared/DialogPrimitives';

type SettingsDraft = {
  displayUnit: 'mm' | 'inches';
  speedTimeUnit: 'minutes' | 'seconds';
  autosaveEnabled: boolean;
  autosaveInterval: number;
  apiEnabled: boolean;
  apiPort: number;
  apiLocalhostOnly: boolean;
  uiTheme: UiTheme;
  darkMode: boolean;
  antialiasing: boolean;
  artworkDisplayMode: ArtworkDisplayMode;
  reduceMotion: boolean;
  clickTolerance: number;
  snapThreshold: number;
  gridSpacing: number;
  nudgeStep: number;
  nudgeStepFine: number;
  nudgeStepCoarse: number;
  scrollZoom: boolean;
  checkForUpdatesOnStartup: boolean;
  allowImportingToToolLayers: boolean;
  customHotkeys: CustomHotkeys;
};

const SETTINGS_DRAFT_KEYS = [
  'displayUnit',
  'speedTimeUnit',
  'autosaveEnabled',
  'autosaveInterval',
  'apiEnabled',
  'apiPort',
  'apiLocalhostOnly',
  'uiTheme',
  'darkMode',
  'antialiasing',
  'artworkDisplayMode',
  'reduceMotion',
  'clickTolerance',
  'snapThreshold',
  'gridSpacing',
  'nudgeStep',
  'nudgeStepFine',
  'nudgeStepCoarse',
  'scrollZoom',
  'checkForUpdatesOnStartup',
  'allowImportingToToolLayers',
  'customHotkeys',
] as const;

type SettingsDraftKey = (typeof SETTINGS_DRAFT_KEYS)[number];
type TabId = 'general' | 'units_grid' | 'display' | 'file_import' | 'shortcuts' | 'accounts';
const accountProviders = ['craftgineer', 'printcutcarve'] as const;

function createDraft(settings: AppSettings): SettingsDraft {
  return {
    displayUnit: settings.display_unit,
    speedTimeUnit: settings.speed_time_unit ?? 'minutes',
    autosaveEnabled: settings.autosave_enabled,
    autosaveInterval: settings.autosave_interval_secs,
    apiEnabled: settings.api_enabled,
    apiPort: settings.api_port,
    apiLocalhostOnly: settings.api_localhost_only,
    uiTheme: settings.ui_theme ?? 'dark',
    darkMode: settings.dark_mode ?? false,
    antialiasing: settings.antialiasing ?? true,
    artworkDisplayMode: settings.artwork_display_mode ?? 'by_layer',
    reduceMotion: settings.reduce_motion ?? false,
    clickTolerance: settings.click_tolerance_px ?? 5,
    snapThreshold: settings.snap_threshold_px ?? 5,
    gridSpacing: settings.grid_spacing_mm,
    nudgeStep: settings.nudge_step_mm,
    nudgeStepFine: settings.nudge_step_fine_mm,
    nudgeStepCoarse: settings.nudge_step_coarse_mm,
    scrollZoom: settings.scroll_zoom ?? true,
    checkForUpdatesOnStartup: settings.check_for_updates_on_startup ?? true,
    allowImportingToToolLayers: settings.allow_importing_to_tool_layers ?? false,
    customHotkeys: { ...(settings.custom_hotkeys ?? {}) },
  };
}

const FALLBACK_DRAFT: SettingsDraft = {
  displayUnit: 'mm',
  speedTimeUnit: 'minutes',
  autosaveEnabled: true,
  autosaveInterval: 120,
  apiEnabled: false,
  apiPort: 5900,
  apiLocalhostOnly: true,
  uiTheme: 'dark',
  darkMode: false,
  antialiasing: true,
  artworkDisplayMode: 'by_layer',
  reduceMotion: false,
  clickTolerance: 5,
  snapThreshold: 5,
  gridSpacing: 10,
  nudgeStep: 5,
  nudgeStepFine: 1,
  nudgeStepCoarse: 20,
  scrollZoom: true,
  checkForUpdatesOnStartup: true,
  allowImportingToToolLayers: false,
  customHotkeys: {},
};

function draftValuesEqual<K extends SettingsDraftKey>(
  key: K,
  left: SettingsDraft[K],
  right: SettingsDraft[K],
): boolean {
  if (key !== 'customHotkeys') return left === right;
  const normalize = (value: SettingsDraft[K]) => Object.entries(value as CustomHotkeys)
    .sort(([leftKey], [rightKey]) => leftKey.localeCompare(rightKey));
  return JSON.stringify(normalize(left)) === JSON.stringify(normalize(right));
}

function SwitchRow(props: {
  label: string;
  description?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  testId?: string;
}) {
  const generatedId = useId();
  const controlId = props.testId ? `${props.testId}-control` : generatedId;
  const descriptionId = props.description ? `${controlId}-description` : undefined;
  return (
    <div className="flex min-h-12 items-center justify-between gap-4 rounded-lg bg-bb-surface/35 px-3 py-2 transition-colors hover:bg-bb-surface/55">
      <div>
        <label htmlFor={controlId} className="text-sm text-bb-text">{props.label}</label>
        {props.description && (
          <div id={descriptionId} className="mt-0.5 max-w-md text-xs leading-5 text-bb-text-muted">
            {props.description}
          </div>
        )}
      </div>
      <button
        id={controlId}
        data-testid={props.testId}
        className={`relative h-5 w-10 shrink-0 rounded-full border transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-bb-accent ${
          props.checked ? 'border-bb-accent bg-bb-accent' : 'border-bb-control-border bg-bb-input'
        }`}
        onClick={() => props.onChange(!props.checked)}
        role="switch"
        aria-checked={props.checked}
        aria-describedby={descriptionId}
      >
        <span
          className={`absolute left-0.5 top-0.5 h-4 w-4 rounded-full bg-white transition-transform ${
            props.checked ? 'translate-x-5' : 'translate-x-0'
          }`}
        />
      </button>
    </div>
  );
}

function NumberRow(props: {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  testId?: string;
}) {
  return (
    <div className="flex min-h-12 items-center justify-between gap-4 rounded-lg bg-bb-surface/35 px-3 py-2 transition-colors hover:bg-bb-surface/55">
      <label className="text-sm text-bb-text">{props.label}</label>
      <NumberStepper
        data-testid={props.testId}
        value={props.value}
        onChange={(e) => props.onChange(Number(e.target.value))}
        min={props.min}
        max={props.max}
        step={props.step}
        className={`${dialogControlClassName} w-24 text-right tabular-nums`}
      />
    </div>
  );
}

export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const { t, i18n } = useTranslation();
  const settings = useAppStore((s) => s.settings);
  const updateSettings = useAppStore((s) => s.updateSettings);

  // Display-unit and speed-unit picker values. Internal enum strings
  // ('mm', 'inches', 'minutes', 'seconds') are not user-facing; the
  // visible labels are derived from i18n keys.
  const displayUnits: ReadonlyArray<'mm' | 'inches'> = ['mm', 'inches'];
  const speedUnits: ReadonlyArray<[ 'minutes' | 'seconds', string ]> = [
    ['minutes', t('dialog.settings.speed_minutes_short')],
    ['seconds', t('dialog.settings.speed_seconds_short')],
  ];
  const tabs = [
    { id: 'general' as const, label: t('dialog.settings.tab.general'), icon: <Settings2 size={14} /> },
    { id: 'units_grid' as const, label: t('dialog.settings.tab.units_grid'), icon: <Ruler size={14} /> },
    { id: 'display' as const, label: t('dialog.settings.tab.display'), icon: <Monitor size={14} /> },
    { id: 'file_import' as const, label: t('dialog.settings.tab.file_import'), icon: <FileInput size={14} /> },
    { id: 'shortcuts' as const, label: t('dialog.hotkey_editor.title'), icon: <Keyboard size={14} /> },
    { id: 'accounts' as const, label: t('connected_accounts.title'), icon: <UserRound size={14} /> },
  ];
  const [draft, setDraft] = useState<SettingsDraft | null>(() => (settings ? createDraft(settings) : null));
  const [activeTab, setActiveTab] = useState<TabId>('general');
  const [saveError, setSaveError] = useState<string | null>(null);
  const [isSaving, setIsSaving] = useState(false);
  const [dataAction, setDataAction] = useState<'import' | 'export' | 'folder' | 'reset' | 'restore' | null>(null);
  const [keptSettings, setKeptSettings] = useState<KeptSettingsCopy | null>(null);
  const [confirmRestore, setConfirmRestore] = useState(false);
  const [dataError, setDataError] = useState<string | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);
  const [conflictFields, setConflictFields] = useState<SettingsDraftKey[]>([]);
  const dirtyFieldsRef = useRef<Set<SettingsDraftKey>>(new Set());
  const baseDraftRef = useRef<SettingsDraft | null>(draft);

  useEffect(() => {
    if (!settings) return;
    const latest = createDraft(settings);

    if (!draft) {
      setDraft(latest);
      dirtyFieldsRef.current.clear();
      baseDraftRef.current = latest;
      setConflictFields([]);
      return;
    }

    const previousBase = baseDraftRef.current ?? latest;
    const nextDraft = { ...draft };
    const nextConflicts: SettingsDraftKey[] = [];
    let draftChanged = false;

    for (const key of SETTINGS_DRAFT_KEYS) {
      if (!dirtyFieldsRef.current.has(key)) {
        if (!draftValuesEqual(key, nextDraft[key], latest[key])) {
          (nextDraft as Record<SettingsDraftKey, SettingsDraft[SettingsDraftKey]>)[key] = latest[key];
          draftChanged = true;
        }
        continue;
      }

      if (!draftValuesEqual(key, previousBase[key], latest[key])
        && !draftValuesEqual(key, draft[key], latest[key])) {
        nextConflicts.push(key);
      }
    }

    baseDraftRef.current = latest;
    setConflictFields(nextConflicts);
    if (draftChanged) setDraft(nextDraft);
  }, [draft, settings]);

  const ready = draft !== null;
  const content = useMemo(() => draft ?? FALLBACK_DRAFT, [draft]);
  const accountsOnly = activeTab === 'accounts' && dirtyFieldsRef.current.size === 0;

  const updateDraft = <K extends keyof SettingsDraft>(key: K, value: SettingsDraft[K]) => {
    setDraft((current) => (current ? { ...current, [key]: value } : current));
    dirtyFieldsRef.current.add(key);
    setConflictFields((current) => current.filter((field) => field !== key));
    setSaveError(null);
  };

  const resolveConflicts = (mode: 'latest' | 'mine') => {
    if (mode === 'latest' && draft && baseDraftRef.current) {
      const latest = baseDraftRef.current;
      setDraft((current) => {
        if (!current) return current;
        const next = { ...current };
        for (const key of conflictFields) {
          (next as Record<SettingsDraftKey, SettingsDraft[SettingsDraftKey]>)[key] = latest[key];
          dirtyFieldsRef.current.delete(key);
        }
        return next;
      });
    }
    setConflictFields([]);
  };

  const handleSave = async () => {
    if (!draft) return;

    try {
      setIsSaving(true);
      setSaveError(null);
      await updateSettings({
        display_unit: draft.displayUnit,
        speed_time_unit: draft.speedTimeUnit,
        autosave_enabled: draft.autosaveEnabled,
        autosave_interval_secs: draft.autosaveInterval,
        api_enabled: draft.apiEnabled,
        api_port: draft.apiPort,
        api_localhost_only: draft.apiLocalhostOnly,
        ui_theme: draft.uiTheme,
        dark_mode: draft.darkMode,
        antialiasing: draft.antialiasing,
        artwork_display_mode: draft.artworkDisplayMode,
        reduce_motion: draft.reduceMotion,
        click_tolerance_px: draft.clickTolerance,
        snap_threshold_px: draft.snapThreshold,
        grid_spacing_mm: draft.gridSpacing,
        nudge_step_mm: draft.nudgeStep,
        nudge_step_fine_mm: draft.nudgeStepFine,
        nudge_step_coarse_mm: draft.nudgeStepCoarse,
        scroll_zoom: draft.scrollZoom,
        check_for_updates_on_startup: draft.checkForUpdatesOnStartup,
        allow_importing_to_tool_layers: draft.allowImportingToToolLayers,
        custom_hotkeys: draft.customHotkeys,
      });
      onClose();
    } catch (e) {
      setSaveError(e instanceof Error ? e.message : String(e));
    } finally {
      setIsSaving(false);
    }
  };

  const replaceDraftFromSettings = (nextSettings: AppSettings) => {
    const nextDraft = createDraft(nextSettings);
    useAppStore.getState().applySettings(nextSettings);
    setDraft(nextDraft);
    baseDraftRef.current = nextDraft;
    dirtyFieldsRef.current.clear();
    setConflictFields([]);
    setSaveError(null);
  };

  const runDataAction = async (
    action: Exclude<typeof dataAction, null>,
    task: typeof appService.openPreferencesFolder,
  ) => {
    try {
      setDataAction(action);
      setDataError(null);
      await task();
    } catch (error) {
      if (!isUserCancel(error)) {
        setDataError(wrapBackendError(String(error)));
      }
    } finally {
      setDataAction(null);
    }
  };

  const importPreferences = () => runDataAction('import', async () => {
    const path = await appService.pickPreferencesImportPath();
    const imported = await appService.importPreferences(path);
    replaceDraftFromSettings(imported);
    useNotificationStore.getState().push(t('notifications.preferences_imported'), 'success');
  });

  const exportPreferences = () => runDataAction('export', async () => {
    const path = await appService.pickPreferencesExportPath();
    await appService.exportPreferences(path);
    useNotificationStore.getState().push(t('notifications.preferences_exported'), 'success');
  });

  const openPreferencesFolder = () => runDataAction('folder', () => appService.openPreferencesFolder());

  // A kept copy exists only after a settings file could not be read, so the
  // restore control stays out of the way unless there is something to restore.
  useEffect(() => {
    let cancelled = false;
    void appService.getKeptSettingsCopy().then((copy) => {
      if (!cancelled) setKeptSettings(copy);
    }).catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  const restoreKeptSettings = () => runDataAction('restore', async () => {
    const restored = await appService.restoreKeptSettings();
    replaceDraftFromSettings(restored.settings);
    setConfirmRestore(false);
    const notifications = useNotificationStore.getState();
    notifications.push(t('notifications.kept_settings_restored'), 'success');
    for (const notice of restored.notices) {
      notifications.push(wrapBackendError(notice), 'warning', { autoDismissMs: null });
    }
  });

  const resetPreferences = () => runDataAction('reset', async () => {
    const reset = await appService.resetPreferences();
    replaceDraftFromSettings(reset);
    setConfirmReset(false);
    useNotificationStore.getState().push(t('notifications.preferences_reset'), 'success');
  });

  return createPortal(
    <>
      <MovableResizableDialogFrame
        title={t('dialog.settings.title')}
        titleId="dialog-title"
        testId="settings-dialog"
        initialWidth={760}
        initialHeight={620}
        minWidth={640}
        minHeight={520}
        onRequestClose={onClose}
        closeOnBackdropClick
        footer={(
          <div>
            {(saveError || conflictFields.length > 0) && (
              <div className="space-y-2 border-b border-bb-border px-4 py-3">
                {saveError && <DialogNotice tone={DIALOG_TONE.error} role="alert">{saveError}</DialogNotice>}
                {conflictFields.length > 0 && (
                  <DialogNotice
                    tone={DIALOG_TONE.warning}
                    role="alert"
                    testId="settings-sync-warning"
                    actions={(
                      <>
                        <DialogButton tone={DIALOG_TONE.quiet} onClick={() => resolveConflicts('latest')}>
                          {t('dialog.settings.use_latest')}
                        </DialogButton>
                        <DialogButton tone={DIALOG_TONE.secondary} onClick={() => resolveConflicts('mine')}>
                          {t('dialog.settings.keep_mine')}
                        </DialogButton>
                      </>
                    )}
                  >
                    {t('dialog.settings.conflict_warning')}
                  </DialogNotice>
                )}
              </div>
            )}
            <DialogFooter>
              <DialogButton tone={DIALOG_TONE.quiet} onClick={onClose}>{t(accountsOnly ? 'common.close' : 'common.cancel')}</DialogButton>
              {!accountsOnly && (
                <DialogButton
                  tone={DIALOG_TONE.primary}
                  icon={<Save size={13} />}
                  onClick={() => void handleSave()}
                  disabled={!ready || isSaving || conflictFields.length > 0}
                >
                  {t('common.save')}
                </DialogButton>
              )}
            </DialogFooter>
          </div>
        )}
      >
        {!ready ? (
          <div className="px-5 py-8 text-sm text-bb-text-muted">{t('dialog.settings.loading')}</div>
        ) : (
          <div className="flex min-h-0 flex-1 bg-bb-bg/20">
            <div className="w-56 shrink-0 border-r border-bb-border bg-bb-surface/30">
              <DialogTabs tabs={tabs} activeTab={activeTab} onChange={setActiveTab} orientation={DIALOG_TAB_ORIENTATION.vertical} />
            </div>

            <div className="flex min-h-0 flex-1 flex-col bg-bb-panel">
              <DialogSectionHeader
                icon={tabs.find((tab) => tab.id === activeTab)?.icon}
                title={tabs.find((tab) => tab.id === activeTab)?.label}
              />
              <div className="min-h-0 flex-1 overflow-y-auto p-5">
              {activeTab === 'accounts' && (
                <div>
                  <p className="text-xs leading-5 text-bb-text-muted">{t('connected_accounts.help')}</p>
                  <div className="divide-y divide-bb-border [&>section]:px-0 [&>section]:py-4">
                    {accountProviders.map(provider => (
                      <CraftgineerPanel key={provider} provider={provider} connections compactConnection />
                    ))}
                  </div>
                </div>
              )}
              {activeTab === 'general' && (
                <div className="space-y-4">
                  <SwitchRow
                    label={t('dialog.settings.autosave')}
                    checked={content.autosaveEnabled}
                    onChange={(v) => updateDraft('autosaveEnabled', v)}
                  />
                  {content.autosaveEnabled && (
                    <NumberRow
                      label={t('dialog.settings.autosave_interval')}
                      value={content.autosaveInterval}
                      onChange={(v) => updateDraft('autosaveInterval', Math.max(30, Math.min(3600, v)))}
                      min={30}
                      max={3600}
                    />
                  )}
                  <SwitchRow
                    label={t('dialog.settings.local_api')}
                    checked={content.apiEnabled}
                    onChange={(v) => updateDraft('apiEnabled', v)}
                  />
                  {content.apiEnabled && (
                    <>
                      <NumberRow
                        label={t('dialog.settings.api_port')}
                        value={content.apiPort}
                        onChange={(v) => updateDraft('apiPort', Math.max(1, Math.min(65535, Math.round(v))))}
                        min={1}
                        max={65535}
                      />
                      <SwitchRow
                        label={t('dialog.settings.allow_network_devices')}
                        description={t('dialog.settings.allow_network_devices_help')}
                        checked={!content.apiLocalhostOnly}
                        onChange={(allowRemoteAccess) => updateDraft('apiLocalhostOnly', !allowRemoteAccess)}
                        testId="toggle-network-api-access"
                      />
                    </>
                  )}
                  <SwitchRow
                    label={t('dialog.settings.check_for_updates')}
                    checked={content.checkForUpdatesOnStartup}
                    onChange={(v) => updateDraft('checkForUpdatesOnStartup', v)}
                    testId="toggle-startup-update-checks"
                  />
                </div>
              )}

              {activeTab === 'units_grid' && (
                <div className="space-y-4">
                    <div className="flex min-h-12 items-center justify-between gap-4 rounded-lg bg-bb-surface/35 px-3 py-2">
                    <label className="text-sm text-bb-text">{t('dialog.settings.display_unit')}</label>
                    <div className="flex gap-1">
                      {displayUnits.map((unit) => (
                        <button
                          key={unit}
                          className={`rounded px-3 py-1 text-xs ${
                            content.displayUnit === unit
                              ? 'border border-bb-accent/45 bg-bb-accent/10 text-bb-text'
                              : 'border border-bb-border bg-bb-bg text-bb-text-muted hover:border-bb-accent/30 hover:bg-bb-hover'
                          }`}
                          onClick={() => updateDraft('displayUnit', unit)}
                        >
                          {unit}
                        </button>
                      ))}
                    </div>
                  </div>
                  <div className="flex min-h-12 items-center justify-between gap-4 rounded-lg bg-bb-surface/35 px-3 py-2">
                    <label className="text-sm text-bb-text">{t('dialog.settings.speed_time_unit')}</label>
                    <div className="flex gap-1">
                      {speedUnits.map(([unit, label]) => (
                        <button
                          key={unit}
                          className={`rounded px-3 py-1 text-xs ${
                            content.speedTimeUnit === unit
                              ? 'border border-bb-accent/45 bg-bb-accent/10 text-bb-text'
                              : 'border border-bb-border bg-bb-bg text-bb-text-muted hover:border-bb-accent/30 hover:bg-bb-hover'
                          }`}
                          onClick={() => updateDraft('speedTimeUnit', unit)}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                  </div>
                  <NumberRow
                    label={labelWithUnit(t('dialog.settings.grid_spacing'), lengthUnitLabel(content.displayUnit))}
                    value={roundDisplayLength(mmToDisplay(content.gridSpacing, content.displayUnit), content.displayUnit)}
                    onChange={(v) => updateDraft('gridSpacing', Math.max(0.1, displayToMm(v, content.displayUnit)))}
                    min={mmToDisplay(0.1, content.displayUnit)}
                    step={lengthStep(content.displayUnit, 0.1, 0.005)}
                    testId="input-grid-spacing"
                  />
                  <NumberRow
                    label={t('dialog.settings.snap_distance')}
                    value={content.snapThreshold}
                    onChange={(v) => updateDraft('snapThreshold', Math.max(1, Math.min(20, v)))}
                    min={1}
                    max={20}
                    testId="input-snap-threshold"
                  />
                  <NumberRow
                    label={t('dialog.settings.click_tolerance')}
                    value={content.clickTolerance}
                    onChange={(v) => updateDraft('clickTolerance', Math.max(1, Math.min(20, v)))}
                    min={1}
                    max={20}
                    testId="input-click-tolerance"
                  />
                  <NumberRow
                    label={labelWithUnit(t('dialog.settings.nudge_step'), lengthUnitLabel(content.displayUnit))}
                    value={roundDisplayLength(mmToDisplay(content.nudgeStep, content.displayUnit), content.displayUnit)}
                    onChange={(v) => updateDraft('nudgeStep', Math.max(0, displayToMm(v, content.displayUnit)))}
                    min={0}
                    step={lengthStep(content.displayUnit, 0.1, 0.005)}
                  />
                  <NumberRow
                    label={labelWithUnit(t('dialog.settings.nudge_fine'), lengthUnitLabel(content.displayUnit))}
                    value={roundDisplayLength(mmToDisplay(content.nudgeStepFine, content.displayUnit), content.displayUnit)}
                    onChange={(v) => updateDraft('nudgeStepFine', Math.max(0, displayToMm(v, content.displayUnit)))}
                    min={0}
                    step={lengthStep(content.displayUnit, 0.1, 0.005)}
                  />
                  <NumberRow
                    label={labelWithUnit(t('dialog.settings.nudge_coarse'), lengthUnitLabel(content.displayUnit))}
                    value={roundDisplayLength(mmToDisplay(content.nudgeStepCoarse, content.displayUnit), content.displayUnit)}
                    onChange={(v) => updateDraft('nudgeStepCoarse', Math.max(0, displayToMm(v, content.displayUnit)))}
                    min={0}
                    step={lengthStep(content.displayUnit, 0.1, 0.005)}
                  />
                </div>
              )}

              {activeTab === 'display' && (
                <div className="space-y-4">
                  <fieldset className="space-y-2 rounded-xl border border-bb-border bg-bb-surface/20 p-3">
                    <legend className="text-sm font-semibold text-bb-text">
                      {t('dialog.settings.appearance')}
                    </legend>
                    <div className="flex items-start justify-between gap-4">
                      <div>
                        <label htmlFor="settings-ui-theme" className="text-sm text-bb-text">
                          {t('dialog.settings.app_appearance')}
                        </label>
                        <div
                          id="settings-ui-theme-help"
                          className="mt-0.5 max-w-md text-xs leading-5 text-bb-text-muted"
                        >
                          {t('dialog.settings.app_appearance_help')}
                        </div>
                      </div>
                      <select
                        id="settings-ui-theme"
                        data-testid="select-ui-theme"
                        aria-describedby="settings-ui-theme-help"
                        value={content.uiTheme}
                        onChange={(event) => updateDraft('uiTheme', event.target.value as UiTheme)}
                        className={`${dialogControlClassName} shrink-0`}
                      >
                        <option value="system">{t('dialog.settings.theme_system')}</option>
                        <option value="light">{t('dialog.settings.theme_light')}</option>
                        <option value="dark">{t('dialog.settings.theme_dark')}</option>
                      </select>
                    </div>
                  </fieldset>
                  <SwitchRow
                    label={t('dialog.settings.dark_background')}
                    checked={content.darkMode}
                    onChange={(v) => updateDraft('darkMode', v)}
                    testId="toggle-dark-mode"
                  />
                  <SwitchRow
                    label={t('dialog.settings.antialiasing')}
                    checked={content.antialiasing}
                    onChange={(v) => updateDraft('antialiasing', v)}
                    testId="toggle-antialiasing"
                  />
                  <div className="flex min-h-12 items-start justify-between gap-4 rounded-lg bg-bb-surface/35 px-3 py-2">
                    <label htmlFor="settings-artwork-display" className="self-center text-sm text-bb-text">
                      {t('menus.window.view_style')}
                    </label>
                    <select
                      id="settings-artwork-display"
                      data-testid="select-artwork-display"
                      value={content.artworkDisplayMode}
                      onChange={(event) => updateDraft('artworkDisplayMode', event.target.value as ArtworkDisplayMode)}
                      className={`${dialogControlClassName} shrink-0`}
                    >
                      <option value="by_layer">{t('menus.window.view_style_wireframe_coarse')}</option>
                      <option value="wireframe">{t('menus.window.view_style_wireframe_smooth')}</option>
                      <option value="filled">{t('menus.window.view_style_filled_coarse')}</option>
                    </select>
                  </div>
                  <SwitchRow
                    label={t('dialog.settings.reduce_motion')}
                    checked={content.reduceMotion}
                    onChange={(v) => updateDraft('reduceMotion', v)}
                    testId="toggle-reduce-motion"
                  />
                  <div className="flex min-h-12 items-center justify-between gap-4 rounded-lg bg-bb-surface/35 px-3 py-2">
                    <label className="text-sm text-bb-text">{t('dialog.settings.scroll_wheel')}</label>
                    <select
                      data-testid="select-scroll-behavior"
                      value={content.scrollZoom ? 'zoom' : 'pan'}
                      onChange={(e) => updateDraft('scrollZoom', e.target.value === 'zoom')}
                      className={dialogControlClassName}
                    >
                      <option value="zoom">{t('dialog.settings.scroll_zoom')}</option>
                      <option value="pan">{t('dialog.settings.scroll_pan')}</option>
                    </select>
                  </div>
                </div>
              )}

              {activeTab === 'file_import' && (
                <div className="space-y-4">
                  <SwitchRow
                    label={t('dialog.settings.allow_import_tool_layers')}
                    checked={content.allowImportingToToolLayers}
                    onChange={(v) => updateDraft('allowImportingToToolLayers', v)}
                    testId="toggle-allow-import-tool-layers"
                  />
                  <div className="overflow-hidden rounded-xl border border-bb-border bg-bb-surface/20">
                    <div className="border-b border-bb-border bg-gradient-to-r from-bb-accent/10 via-bb-surface/45 to-transparent px-3 py-2 text-xs font-semibold uppercase tracking-[0.12em] text-bb-text">
                      {t('menus.file.preferences')}
                    </div>
                    <div className="space-y-2 p-3">
                      {dataError && (
                        <DialogNotice tone={DIALOG_TONE.error} role="alert">{dataError}</DialogNotice>
                      )}
                      <div className="grid grid-cols-2 gap-2">
                        <DialogButton
                          icon={<Upload size={13} />}
                          disabled={dataAction !== null}
                          onClick={() => { void importPreferences(); }}
                        >
                          {t('menus.file.import_preferences')}
                        </DialogButton>
                        <DialogButton
                          icon={<Download size={13} />}
                          disabled={dataAction !== null}
                          onClick={() => { void exportPreferences(); }}
                        >
                          {t('menus.file.export_preferences')}
                        </DialogButton>
                        <DialogButton
                          icon={<FolderOpen size={13} />}
                          className="col-span-2"
                          disabled={dataAction !== null}
                          onClick={() => { void openPreferencesFolder(); }}
                        >
                          {t('menus.file.open_preferences_folder')}
                        </DialogButton>
                      </div>
                      {keptSettings && (confirmRestore ? (
                        <DialogNotice
                          tone={DIALOG_TONE.warning}
                          role="alert"
                          actions={(
                            <>
                              <DialogButton tone={DIALOG_TONE.quiet} onClick={() => setConfirmRestore(false)}>
                                {t('common.cancel')}
                              </DialogButton>
                              <DialogButton tone={DIALOG_TONE.danger} disabled={dataAction !== null} onClick={() => { void restoreKeptSettings(); }}>
                                {t('common.ok')}
                              </DialogButton>
                            </>
                          )}
                        >
                          {t('menus.file.restore_kept_settings_confirm', {
                            date: new Date(keptSettings.kept_at).toLocaleString(i18n.language),
                          })}
                        </DialogNotice>
                      ) : (
                        <DialogButton
                          icon={<History size={13} />}
                          className="w-full"
                          disabled={dataAction !== null}
                          onClick={() => setConfirmRestore(true)}
                        >
                          {t('menus.file.restore_kept_settings')}
                        </DialogButton>
                      ))}
                      {confirmReset ? (
                        <DialogNotice
                          tone={DIALOG_TONE.warning}
                          role="alert"
                          actions={(
                            <>
                              <DialogButton tone={DIALOG_TONE.quiet} onClick={() => setConfirmReset(false)}>
                                {t('common.cancel')}
                              </DialogButton>
                              <DialogButton tone={DIALOG_TONE.danger} disabled={dataAction !== null} onClick={() => { void resetPreferences(); }}>
                                {t('common.ok')}
                              </DialogButton>
                            </>
                          )}
                        >
                          {t('menus.file.reset_preferences_confirm')}
                        </DialogNotice>
                      ) : (
                        <DialogButton
                          tone={DIALOG_TONE.danger}
                          icon={<RotateCcw size={13} />}
                          className="w-full"
                          disabled={dataAction !== null}
                          onClick={() => setConfirmReset(true)}
                        >
                          {t('menus.file.reset_preferences')}
                        </DialogButton>
                      )}
                    </div>
                  </div>
                </div>
              )}
              {activeTab === 'shortcuts' && (
                <div className="flex h-full min-h-[360px]">
                  <HotkeySettingsPanel
                    value={content.customHotkeys}
                    onChange={(value) => updateDraft('customHotkeys', value)}
                    disabled={isSaving}
                  />
                </div>
              )}
              </div>
            </div>
          </div>
        )}
      </MovableResizableDialogFrame>
    </>,
    document.body,
  );
}
