import { inRange, agentPreferenceError, agentPreferenceTypeError } from '../../commands/dialogControl';
import { useAutoStartStore } from '../../stores/autoStartStore';
import { useFootPedalStore } from '../../stores/footPedalStore';
import { AgentPermissions, type AgentPolicy } from './AgentPermissions';
import { invoke } from '../../services/invoke';
import { ToolButton } from '../shared/ToolButton';
import { isUserCancel } from '../../utils/userCancel';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { appService, type PreferenceGroups, type KeptSettingsCopy } from '../../services/appService';
import { playJobCompletedSound, unlockJobAudio } from '../../utils/jobSound';
import { wrapBackendError } from '../../i18n/errors';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { SegmentedControl } from '../shared/SegmentedControl';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { DeviceSection } from '../machine/DeviceSection';
import { displayGridSpacing, gridSpacingFromDisplay, minGridSpacing, mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import type { AppSettings, ArtworkDisplayMode, UiTheme } from '../../types/commands';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { Download, FileInput, FolderOpen, History, Keyboard, Monitor, RotateCcw, Ruler, Save, Settings2, Upload, UserRound } from '../../icons';
import { CraftgineerPanel } from '../panels/CraftgineerPanel';
import type { CustomHotkeys } from '../../commands/commandRegistry';
import { HotkeySettingsPanel } from './HotkeySettingsPanel';
import {
  DialogButton,
  DialogFooter,
  DialogNotice,
  DialogSectionHeader,
  DialogTabs,
  DIALOG_TONE,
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
  clickTolerance: number;
  snapThreshold: number;
  gridSpacing: number;
  nudgeStep: number;
  nudgeStepFine: number;
  nudgeStepCoarse: number;
  scrollZoom: boolean;
  checkForUpdatesOnStartup: boolean;
  jobCompletionSound: boolean;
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
  'clickTolerance',
  'snapThreshold',
  'gridSpacing',
  'nudgeStep',
  'nudgeStepFine',
  'nudgeStepCoarse',
  'scrollZoom',
  'checkForUpdatesOnStartup',
  'jobCompletionSound',
  'allowImportingToToolLayers',
  'customHotkeys',
] as const;

type SettingsDraftKey = (typeof SETTINGS_DRAFT_KEYS)[number];
type TabId = 'general' | 'units_grid' | 'display' | 'file_import' | 'shortcuts' | 'accounts' | 'agents';
const accountProviders = ['craftgineer', 'printcutcarve'] as const;
const THEME_HELP_ID = 'settings-ui-theme-help';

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
    clickTolerance: settings.click_tolerance_px ?? 5,
    snapThreshold: settings.snap_threshold_px ?? 5,
    gridSpacing: settings.grid_spacing_mm,
    nudgeStep: settings.nudge_step_mm,
    nudgeStepFine: settings.nudge_step_fine_mm,
    nudgeStepCoarse: settings.nudge_step_coarse_mm,
    scrollZoom: settings.scroll_zoom ?? true,
    checkForUpdatesOnStartup: settings.check_for_updates_on_startup ?? true,
    jobCompletionSound: settings.job_completion_sound ?? true,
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
  clickTolerance: 5,
  snapThreshold: 5,
  gridSpacing: 10,
  nudgeStep: 5,
  nudgeStepFine: 1,
  nudgeStepCoarse: 20,
  scrollZoom: true,
  checkForUpdatesOnStartup: true,
  jobCompletionSound: true,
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

/** An on/off row: a switch with a constant name, as on the Properties panel. */
function SwitchRow(props: {
  label: string;
  description?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  testId?: string;
}) {
  const descriptionId = useId();
  return (
    <div>
      <label className="flex min-h-bb-control cursor-pointer items-center justify-between gap-3 text-label">
        <span className="text-bb-text-muted">{props.label}</span>
        <ToggleSwitch
          role="switch"
          active={props.checked}
          aria-label={props.label}
          describedBy={props.description ? descriptionId : undefined}
          onClick={() => props.onChange(!props.checked)}
          testId={props.testId}
        />
      </label>
      {props.description && (
        <p id={descriptionId} className="m-0 max-w-md text-hint text-bb-text-muted">
          {props.description}
        </p>
      )}
    </div>
  );
}

/** A choice row (mm | inches): the visible label names the radio group. */
function ChoiceRow<T extends string>(props: {
  label: string;
  value: T;
  options: ReadonlyArray<{ value: T; label: string }>;
  onChange: (value: T) => void;
}) {
  return (
    <div className="flex min-h-bb-control items-center justify-between gap-3 text-label">
      <span aria-hidden="true" className="text-bb-text-muted">{props.label}</span>
      <SegmentedControl label={props.label} value={props.value} options={props.options} onChange={props.onChange} />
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
    { id: 'agents' as const, label: t('agentAccess.tab'), icon: <Settings2 size={14} /> },
    { id: 'accounts' as const, label: t('connected_accounts.title'), icon: <UserRound size={14} /> },
  ];
  const [draft, setDraft] = useState<SettingsDraft | null>(() => (settings ? createDraft(settings) : null));
  const [permissions, setPermissions] = useState<AgentPolicy | null>(null);
  const [activeTab, setActiveTab] = useState<TabId>('general');
  const [saveError, setSaveError] = useState<string | null>(null);
  const [isSaving, setIsSaving] = useState(false);
  const [includeProfiles, setIncludeProfiles] = useState(false);
  const [groups, setGroups] = useState<PreferenceGroups>({
    general: true, layout: true, hotkeys: true, presets: true, profiles: false,
  });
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
  const accountsOnly = activeTab === 'accounts' && !permissions && dirtyFieldsRef.current.size === 0;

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

  const handleSave = async (fromOwner = false) => {
    if (!draft) return;

    try {
      setIsSaving(true);
      setSaveError(null);
      if (!permissions || dirtyFieldsRef.current.size > 0) await updateSettings({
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
        click_tolerance_px: draft.clickTolerance,
        snap_threshold_px: draft.snapThreshold,
        grid_spacing_mm: draft.gridSpacing,
        nudge_step_mm: draft.nudgeStep,
        nudge_step_fine_mm: draft.nudgeStepFine,
        nudge_step_coarse_mm: draft.nudgeStepCoarse,
        scroll_zoom: draft.scrollZoom,
        check_for_updates_on_startup: draft.checkForUpdatesOnStartup,
        job_completion_sound: draft.jobCompletionSound,
        allow_importing_to_tool_layers: draft.allowImportingToToolLayers,
        custom_hotkeys: draft.customHotkeys,
      });
      if (fromOwner && permissions) {
        await invoke('save_agent_permissions', { policy: permissions });
        useAutoStartStore.getState().stop();
        useFootPedalStore.getState().disarm();
      }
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
    if (!Object.values(groups).some(Boolean)) {
      setDataError(t('errors.preferences_select'));
      return;
    }
    const path = await appService.pickPreferencesImportPath();
    const imported = groups.general && groups.layout && groups.hotkeys && groups.presets && !groups.profiles
      ? await appService.importPreferences(path)
      : await appService.importPreferences(path, groups);
    replaceDraftFromSettings(imported);
    setGroups(current => ({ ...current, profiles: false }));
    useNotificationStore.getState().push(t('notifications.preferences_imported'), 'success');
  });

  const exportPreferences = () => runDataAction('export', async () => {
    const path = await appService.pickPreferencesExportPath();
    if (includeProfiles) await appService.exportPreferences(path, true);
    else await appService.exportPreferences(path);
    setIncludeProfiles(false);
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

  const themeOptions: Array<{ value: UiTheme; label: string }> = [
    { value: 'system', label: t('dialog.settings.theme_system') },
    { value: 'light', label: t('dialog.settings.theme_light') },
    { value: 'dark', label: t('dialog.settings.theme_dark') },
  ];
  const artworkDisplayOptions: Array<{ value: ArtworkDisplayMode; label: string }> = [
    { value: 'by_layer', label: t('menus.window.view_style_wireframe_coarse') },
    { value: 'wireframe', label: t('menus.window.view_style_wireframe_smooth') },
    { value: 'filled', label: t('menus.window.view_style_filled_coarse') },
  ];
  const scrollOptions = [
    { value: 'zoom', label: t('dialog.settings.scroll_zoom') },
    { value: 'pan', label: t('dialog.settings.scroll_pan') },
  ];
  const editablePreferences = draft && !isSaving ? ['tab', ...Object.keys(draft).filter(k => k !== 'customHotkeys')] : [];
  const agentTabs = tabs.map(tab => tab.id).filter(id => id !== 'agents' && id !== 'accounts');
  const preferenceChoices: Partial<Record<SettingsDraftKey, readonly string[]>> = {
    displayUnit: displayUnits, speedTimeUnit: speedUnits.map(([unit]) => unit),
    uiTheme: themeOptions.map(item => item.value), artworkDisplayMode: artworkDisplayOptions.map(item => item.value),
  };
  const activeTabInfo = tabs.find((tab) => tab.id === activeTab);
  // The hotkey list scrolls inside itself; every other page scrolls as a whole.
  const fillHeight = activeTab === 'shortcuts' ? 'min-h-0 flex-1' : '';

  return createPortal(
    <>
      <MovableResizableDialogFrame
        title={t('dialog.settings.title')}
        titleId="dialog-title"
        agentControls={permissions || activeTab === 'agents' || accountsOnly ? undefined : {
          editable: editablePreferences,
          actions: !isSaving && conflictFields.length ? {
            use_latest: () => resolveConflicts('latest'), keep_mine: () => resolveConflicts('mine'),
          } : {},
          choices: { ...preferenceChoices, tab: agentTabs },
          state: { ...draft, tab: activeTab, conflicts: conflictFields, error: saveError },
          apply: ready && !isSaving && !conflictFields.length ? handleSave : undefined,
          change: (key, value) => {
            if (key === 'tab' && !isSaving && agentTabs.some(tab => tab === value)) {
              setActiveTab(value as TabId);
              return;
            }
            if (!draft || isSaving || !Object.prototype.hasOwnProperty.call(draft, key)) throw agentPreferenceError();
            const field = key as SettingsDraftKey;
            const current = draft[field];
            if (typeof value === 'string' && !preferenceChoices[field]?.includes(value)) throw agentPreferenceTypeError();
            if (typeof current !== typeof value || typeof current === 'object' || value === null || (typeof value === 'number' && !Number.isFinite(value))) {
              throw agentPreferenceTypeError();
            }
            if (typeof value === 'number') {
              switch (field) {
                case 'autosaveInterval': inRange(value, 30, 3600, true); break;
                case 'apiPort': inRange(value, 1, 65535, true); break;
                case 'clickTolerance': case 'snapThreshold': inRange(value, 1, 20); break;
                case 'gridSpacing': inRange(value, displayToMm(minGridSpacing(draft.displayUnit), draft.displayUnit), Infinity); break;
                case 'nudgeStep': case 'nudgeStepFine': case 'nudgeStepCoarse': inRange(value, 0, Infinity); break;
              }
            }
            updateDraft(field, value as SettingsDraft[SettingsDraftKey]);
          },
        }}
        testId="settings-dialog"
        initialWidth={760}
        initialHeight={620}
        minWidth={640}
        minHeight={520}
        onRequestClose={onClose}
        closeOnBackdropClick
        footer={accountsOnly && !saveError && conflictFields.length === 0 ? undefined : (
          <div>
            {(saveError || conflictFields.length > 0) && (
              <div className={`space-y-2 px-4 py-3 ${accountsOnly ? '' : 'border-b border-bb-border'}`}>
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
            {!accountsOnly && (
              <DialogFooter>
                <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose}>{t('common.cancel')}</DialogButton>
                <DialogButton
                  tone={DIALOG_TONE.primary}
                  icon={<Save size={13} />}
                  onClick={() => void handleSave(true)}
                  disabled={!ready || isSaving || conflictFields.length > 0}
                >
                  {t('common.save')}
                </DialogButton>
              </DialogFooter>
            )}
          </div>
        )}
      >
        {!ready ? (
          <div className="px-5 py-8 text-label text-bb-text-muted">{t('dialog.settings.loading')}</div>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col bg-bb-bg/20">
            <DialogTabs tabs={tabs} activeTab={activeTab} onChange={setActiveTab} />

            <div className="scrollbar-safe-edge flex min-h-0 flex-1 flex-col overflow-y-auto bg-bb-panel px-4 py-3">
              <div className={`mx-auto flex w-full max-w-3xl flex-col ${fillHeight}`}>
                <DialogSectionHeader icon={activeTabInfo?.icon} title={activeTabInfo?.label} />
                <div className={`flex flex-col pb-2 pt-3 ${fillHeight}`}>
                  {activeTab === 'agents' && <AgentPermissions draft={permissions} change={setPermissions} />}
                  {activeTab === 'accounts' && (
                    <div className="px-3">
                      <p className="m-0 text-hint text-bb-text-muted">{t('connected_accounts.help')}</p>
                      <div className="divide-y divide-bb-border [&>section]:px-0 [&>section]:py-4">
                        {accountProviders.map(provider => (
                          <CraftgineerPanel key={provider} provider={provider} connections compactConnection />
                        ))}
                      </div>
                    </div>
                  )}
                  {activeTab === 'general' && (
                    <div className="space-y-2 px-3">
                      <SwitchRow
                        label={t('dialog.settings.autosave')}
                        checked={content.autosaveEnabled}
                        onChange={(v) => updateDraft('autosaveEnabled', v)}
                      />
                      {content.autosaveEnabled && (
                        <NumberInput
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
                          <NumberInput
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
                      <SwitchRow
                        label={t('dialog.settings.job_completion_sound')}
                        description={t('dialog.settings.job_completion_sound_help')}
                        checked={content.jobCompletionSound}
                        onChange={(v) => updateDraft('jobCompletionSound', v)}
                        testId="toggle-job-completion-sound"
                      />
                      {content.jobCompletionSound && (
                        <div className="flex justify-end">
                          <DialogButton
                            tone={DIALOG_TONE.secondary}
                            onClick={() => {
                              unlockJobAudio();
                              playJobCompletedSound();
                            }}
                          >
                            {t('dialog.settings.test_sound')}
                          </DialogButton>
                        </div>
                      )}
                    </div>
                  )}

                  {activeTab === 'units_grid' && (
                    <div className="space-y-2 px-3">
                      <ChoiceRow
                        label={t('dialog.settings.display_unit')}
                        value={content.displayUnit}
                        options={displayUnits.map((unit) => ({ value: unit, label: unit }))}
                        onChange={(unit) => updateDraft('displayUnit', unit)}
                      />
                      <ChoiceRow
                        label={t('dialog.settings.speed_time_unit')}
                        value={content.speedTimeUnit}
                        options={speedUnits.map(([unit, label]) => ({ value: unit, label }))}
                        onChange={(unit) => updateDraft('speedTimeUnit', unit)}
                      />
                      <NumberInput
                        // Remounts with the unit, so the field's accessible name follows its label.
                        key={`grid_spacing-${content.displayUnit}`}
                        label={labelWithUnit(t('dialog.settings.grid_spacing'), lengthUnitLabel(content.displayUnit))}
                        value={displayGridSpacing(content.gridSpacing, content.displayUnit)}
                        onChange={(v) => updateDraft('gridSpacing', gridSpacingFromDisplay(v, content.displayUnit))}
                        min={minGridSpacing(content.displayUnit)}
                        // Typing 0.25 passes through 0, which is not a spacing.
                        commit="blur"
                        step={lengthStep(content.displayUnit, 0.1, 0.005)}
                        testId="input-grid-spacing"
                      />
                      <NumberInput
                        label={t('dialog.settings.snap_distance')}
                        value={content.snapThreshold}
                        onChange={(v) => updateDraft('snapThreshold', Math.max(1, Math.min(20, v)))}
                        min={1}
                        max={20}
                        testId="input-snap-threshold"
                      />
                      <NumberInput
                        label={t('dialog.settings.click_tolerance')}
                        value={content.clickTolerance}
                        onChange={(v) => updateDraft('clickTolerance', Math.max(1, Math.min(20, v)))}
                        min={1}
                        max={20}
                        testId="input-click-tolerance"
                      />
                      <NumberInput
                        // Remounts with the unit, so the field's accessible name follows its label.
                        key={`nudge_step-${content.displayUnit}`}
                        label={labelWithUnit(t('dialog.settings.nudge_step'), lengthUnitLabel(content.displayUnit))}
                        value={roundDisplayLength(mmToDisplay(content.nudgeStep, content.displayUnit), content.displayUnit)}
                        onChange={(v) => updateDraft('nudgeStep', Math.max(0, displayToMm(v, content.displayUnit)))}
                        min={0}
                        step={lengthStep(content.displayUnit, 0.1, 0.005)}
                      />
                      <NumberInput
                        // Remounts with the unit, so the field's accessible name follows its label.
                        key={`nudge_fine-${content.displayUnit}`}
                        label={labelWithUnit(t('dialog.settings.nudge_fine'), lengthUnitLabel(content.displayUnit))}
                        value={roundDisplayLength(mmToDisplay(content.nudgeStepFine, content.displayUnit), content.displayUnit)}
                        onChange={(v) => updateDraft('nudgeStepFine', Math.max(0, displayToMm(v, content.displayUnit)))}
                        min={0}
                        step={lengthStep(content.displayUnit, 0.1, 0.005)}
                      />
                      <NumberInput
                        // Remounts with the unit, so the field's accessible name follows its label.
                        key={`nudge_coarse-${content.displayUnit}`}
                        label={labelWithUnit(t('dialog.settings.nudge_coarse'), lengthUnitLabel(content.displayUnit))}
                        value={roundDisplayLength(mmToDisplay(content.nudgeStepCoarse, content.displayUnit), content.displayUnit)}
                        onChange={(v) => updateDraft('nudgeStepCoarse', Math.max(0, displayToMm(v, content.displayUnit)))}
                        min={0}
                        step={lengthStep(content.displayUnit, 0.1, 0.005)}
                      />
                    </div>
                  )}

                  {activeTab === 'display' && (
                    <div>
                      <DeviceSection title={t('dialog.settings.appearance')}>
                        <Select
                          label={t('dialog.settings.app_appearance')}
                          value={content.uiTheme}
                          options={themeOptions}
                          onChange={(value) => updateDraft('uiTheme', value as UiTheme)}
                          testId="select-ui-theme"
                          describedBy={THEME_HELP_ID}
                        />
                        <p id={THEME_HELP_ID} className="m-0 max-w-md text-hint text-bb-text-muted">
                          {t('dialog.settings.app_appearance_help')}
                        </p>
                      </DeviceSection>
                      <div className="space-y-2 px-3 pt-4">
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
                        <Select
                          label={t('menus.window.view_style')}
                          value={content.artworkDisplayMode}
                          options={artworkDisplayOptions}
                          onChange={(value) => updateDraft('artworkDisplayMode', value as ArtworkDisplayMode)}
                          testId="select-artwork-display"
                        />
                        <Select
                          label={t('dialog.settings.scroll_wheel')}
                          value={content.scrollZoom ? 'zoom' : 'pan'}
                          options={scrollOptions}
                          onChange={(value) => updateDraft('scrollZoom', value === 'zoom')}
                          testId="select-scroll-behavior"
                        />
                      </div>
                    </div>
                  )}

                  {activeTab === 'file_import' && (
                    <div>
                      <div className="px-3">
                        <SwitchRow
                          label={t('dialog.settings.allow_import_tool_layers')}
                          checked={content.allowImportingToToolLayers}
                          onChange={(v) => updateDraft('allowImportingToToolLayers', v)}
                          testId="toggle-allow-import-tool-layers"
                        />
                      </div>
                      <DeviceSection title={t('menus.file.preferences')}>
                        <div className="space-y-2">
                          <SwitchRow label={t('workshop.portable')} description={t('workshop.local')}
                            checked={includeProfiles} onChange={setIncludeProfiles} />
                          <details className="text-label">
                            <summary className="cursor-pointer text-bb-text">{t('workshop.restore')}</summary>
                            {(Object.keys(groups) as (keyof PreferenceGroups)[]).map(key => (
                              <SwitchRow key={key} label={t(`workshop.${key}`)}
                                checked={groups[key]} description={key === 'profiles' ? t('workshop.new_profiles') : undefined}
                                onChange={value => setGroups(current => ({ ...current, [key]: value }))} />
                            ))}
                          </details>
                          {dataError && (
                            <DialogNotice tone={DIALOG_TONE.error} role="alert">{dataError}</DialogNotice>
                          )}
                          <div className="flex flex-wrap items-center justify-center gap-1.5">
                            <ToolButton label={t('menus.file.import_preferences')} icon={<Upload size={16} aria-hidden />}
                              disabled={dataAction !== null}
                              onClick={() => { void importPreferences(); }} />
                            <ToolButton label={t('menus.file.export_preferences')} icon={<Download size={16} aria-hidden />}
                              disabled={dataAction !== null}
                              onClick={() => { void exportPreferences(); }} />
                            <ToolButton label={t('menus.file.open_preferences_folder')} icon={<FolderOpen size={16} aria-hidden />}
                              disabled={dataAction !== null}
                              onClick={() => { void openPreferencesFolder(); }} />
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
                                  <DialogButton tone={DIALOG_TONE.secondary} disabled={dataAction !== null} onClick={() => { void restoreKeptSettings(); }}>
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
                                  <DialogButton tone={DIALOG_TONE.secondary} disabled={dataAction !== null} onClick={() => { void resetPreferences(); }}>
                                    {t('common.ok')}
                                  </DialogButton>
                                </>
                              )}
                            >
                              {t('menus.file.reset_preferences_confirm')}
                            </DialogNotice>
                          ) : (
                            <DialogButton
                              icon={<RotateCcw size={13} />}
                              className="w-full"
                              disabled={dataAction !== null}
                              onClick={() => setConfirmReset(true)}
                            >
                              {t('menus.file.reset_preferences')}
                            </DialogButton>
                          )}
                        </div>
                      </DeviceSection>
                    </div>
                  )}
                  {activeTab === 'shortcuts' && (
                    <div className="flex min-h-[360px] flex-1 px-3">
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
          </div>
        )}
      </MovableResizableDialogFrame>
    </>,
    document.body,
  );
}
