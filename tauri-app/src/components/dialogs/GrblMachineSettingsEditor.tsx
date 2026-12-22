import { useCallback, useEffect, useMemo, useRef, useState, type ChangeEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ChevronDown,
  ChevronRight,
  Download,
  RefreshCw,
  RotateCcw,
  Ruler,
  Search,
  TriangleAlert,
  Upload,
} from '../../icons';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { useNotificationStore } from '../../stores/notificationStore';
import type { MachineProfile } from '../../types/machine';
import {
  DialogButton,
  DialogNotice,
  DIALOG_TONE,
  dialogControlClassName,
} from '../shared/DialogPrimitives';
import { EmptyState } from '../shared/EmptyState';
import {
  buildGrblExportDocument,
  calculateCalibratedStepsPerMm,
  computeStagedDiffs,
  getGrblSettingMetadata,
  GRBL_GROUP_ORDER,
  GRBL_GROUP_TITLE_KEYS,
  isBitmaskBitSet,
  loadGrblBackups,
  parseGrblKeyNumber,
  parseGrblSettingsImport,
  sameGrblNumericValue,
  saveGrblAutoBackup,
  toggleBitmaskBit,
  type GrblBackupSnapshot,
  type GrblSettingGroupId,
  type GrblSettingMetadata,
} from './grblSettingsMetadata';

function formatErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function normalizeStringRecord(payload: unknown): Record<string, string> {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return {};
  }
  return Object.fromEntries(Object.entries(payload).map(([key, value]) => [key, String(value)]));
}

function triggerJsonDownload(filename: string, content: string): void {
  const blob = new Blob([content], { type: 'application/json;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  URL.revokeObjectURL(url);
}

function formatBackupTimestamp(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString(undefined, {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}

export function GrblMachineSettingsEditor() {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  const sessionState = useMachineStore((s) => s.sessionState);
  const runtimeControllerModel = useMachineStore((s) => s.runtimeControllerModel);

  const [settings, setSettings] = useState<Record<string, string>>({});
  const [staged, setStaged] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [statusNotice, setStatusNotice] = useState<string | null>(null);
  const [writing, setWriting] = useState(false);
  const [profileApplyBusy, setProfileApplyBusy] = useState(false);
  const [syncSValueBusy, setSyncSValueBusy] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [collapsedGroups, setCollapsedGroups] = useState<Partial<Record<GrblSettingGroupId, boolean>>>(
    {},
  );
  const [backups, setBackups] = useState<GrblBackupSnapshot[]>(() => loadGrblBackups());

  // Inline axis calibration ($100/$101/$102)
  const [calibratingKey, setCalibratingKey] = useState<string | null>(null);
  const [calibrateRequested, setCalibrateRequested] = useState('100');
  const [calibrateMeasured, setCalibrateMeasured] = useState('');

  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const fetchSettings = useCallback(() => {
    let cancelled = false;
    setLoading(true);
    setLoadError(null);
    machineService
      .getGrblSettings()
      .then((s) => {
        if (cancelled) return;
        const normalized = normalizeStringRecord(s);
        setSettings(normalized);
        setStaged({});
        setSaveError(null);
        useMachineStore.setState({ controllerSettings: normalized });
        setLoading(false);
      })
      .catch((err) => {
        if (cancelled) return;
        setSettings({});
        setLoadError(formatErrorMessage(err));
        setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => fetchSettings(), [fetchSettings]);

  const activeProfile = activeProfileId
    ? profiles.find((profile) => profile.id === activeProfileId) ?? null
    : null;

  const effectiveValue = useCallback(
    (key: string): string => (key in staged ? staged[key] : settings[key] ?? ''),
    [settings, staged],
  );

  const stageValue = useCallback(
    (key: string, nextValue: string) => {
      setSaveError(null);
      setStaged((prev) => {
        const live = settings[key] ?? '';
        if (sameGrblNumericValue(live, nextValue)) {
          if (!(key in prev)) return prev;
          const copy = { ...prev };
          delete copy[key];
          return copy;
        }
        return { ...prev, [key]: nextValue };
      });
    },
    [settings],
  );

  const diffs = useMemo(() => computeStagedDiffs(settings, staged), [settings, staged]);
  const writeBlocked =
    sessionState === 'running' || sessionState === 'paused' || sessionState === 'alarm';

  const grblNumber = useCallback(
    (key: string): number | null => {
      const raw = settings[key];
      if (raw === undefined || raw.trim() === '') return null;
      const parsed = Number(raw);
      return Number.isFinite(parsed) ? parsed : null;
    },
    [settings],
  );

  const liveLaserMode = grblNumber('$32');
  const effectiveLaserModeRaw = effectiveValue('$32').trim();
  const effectiveLaserMode =
    effectiveLaserModeRaw === '' ? null : Number(effectiveLaserModeRaw);
  const showLaserModeWarning =
    (liveLaserMode !== null && liveLaserMode === 0) ||
    (effectiveLaserMode !== null && Number.isFinite(effectiveLaserMode) && effectiveLaserMode === 0);

  const liveSValueMax = grblNumber('$30');
  const positiveLiveSValueMax = liveSValueMax !== null && liveSValueMax > 0 ? liveSValueMax : null;
  const sValueMismatch =
    activeProfile !== null &&
    positiveLiveSValueMax !== null &&
    Math.round(positiveLiveSValueMax) !== Math.round(activeProfile.s_value_max);

  const axisRates = [grblNumber('$110'), grblNumber('$111')].filter(
    (value): value is number => value !== null && value > 0,
  );
  const profileMaxSpeed = axisRates.length > 0 ? Math.min(...axisRates) : null;
  const canApplyToProfile =
    activeProfile !== null && (positiveLiveSValueMax !== null || profileMaxSpeed !== null);

  const handleApplyToProfile = async () => {
    if (!activeProfile || !canApplyToProfile) return;
    const nextProfile: MachineProfile = { ...activeProfile };
    if (positiveLiveSValueMax !== null) {
      nextProfile.s_value_max = Math.round(positiveLiveSValueMax);
    }
    if (profileMaxSpeed !== null) {
      nextProfile.max_speed_mm_min = Math.round(profileMaxSpeed);
    }
    try {
      setProfileApplyBusy(true);
      await saveProfile(nextProfile);
      useNotificationStore
        .getState()
        .push(t('dialog.device_settings.grbl_applied_to_profile'), 'success');
    } catch (err) {
      const msg = formatErrorMessage(err);
      setSaveError(msg);
      useNotificationStore.getState().push(msg, 'error');
    } finally {
      setProfileApplyBusy(false);
    }
  };

  const handleSyncSValueOnly = async () => {
    if (!activeProfile || positiveLiveSValueMax === null) return;
    try {
      setSyncSValueBusy(true);
      await saveProfile({
        ...activeProfile,
        s_value_max: Math.round(positiveLiveSValueMax),
      });
      useNotificationStore
        .getState()
        .push(
          t('dialog.device_settings.grbl_editor.s_value_synced', {
            value: Math.round(positiveLiveSValueMax),
          }),
          'success',
        );
    } catch (err) {
      const msg = formatErrorMessage(err);
      setSaveError(msg);
      useNotificationStore.getState().push(msg, 'error');
    } finally {
      setSyncSValueBusy(false);
    }
  };

  const handleRevertAll = () => {
    setStaged({});
    setSaveError(null);
    setStatusNotice(null);
    setCalibratingKey(null);
  };

  const handleWriteStaged = async () => {
    if (diffs.length === 0 || writing || writeBlocked) return;
    const invalidDiff = diffs.find((diff) => diff.numericValue === null);
    if (invalidDiff) {
      const msg = t('dialog.device_settings.grbl_value_number');
      setSaveError(`${invalidDiff.key}: ${msg}`);
      useNotificationStore.getState().push(msg, 'error');
      return;
    }

    setWriting(true);
    setSaveError(null);
    setStatusNotice(null);

    // Always capture a timestamped pre-write backup before mutating controller EEPROM.
    const updatedBackups = saveGrblAutoBackup(
      settings,
      activeProfile?.id ?? null,
      activeProfile?.name ?? null,
    );
    setBackups(updatedBackups);

    const nextLive = { ...settings };
    const remainingStaged = { ...staged };
    let writtenCount = 0;

    try {
      for (const diff of diffs) {
        await machineService.setGrblSetting(diff.id, diff.numericValue!);
        nextLive[diff.key] = String(diff.numericValue!);
        delete remainingStaged[diff.key];
        writtenCount += 1;
      }
      setSettings(nextLive);
      setStaged(remainingStaged);
      useMachineStore.setState({ controllerSettings: nextLive });
      const msg = t('dialog.device_settings.grbl_editor.write_success', { count: writtenCount });
      setStatusNotice(msg);
      useNotificationStore.getState().push(msg, 'success');
    } catch (err) {
      setSettings(nextLive);
      setStaged(remainingStaged);
      useMachineStore.setState({ controllerSettings: nextLive });
      const msg = formatErrorMessage(err);
      setSaveError(msg);
      useNotificationStore.getState().push(msg, 'error');
    } finally {
      setWriting(false);
    }
  };

  const handleExportJson = () => {
    const doc = buildGrblExportDocument(settings, activeProfile?.name ?? null);
    const stamp = doc.exported_at.replace(/[:.]/g, '-');
    triggerJsonDownload(`grbl-settings-${stamp}.json`, JSON.stringify(doc, null, 2));
    const msg = t('dialog.device_settings.grbl_editor.export_success');
    setStatusNotice(msg);
    useNotificationStore.getState().push(msg, 'success');
  };

  const handleImportFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = '';
    if (!file) return;
    try {
      const text = await file.text();
      const parsed = parseGrblSettingsImport(text);
      if (!parsed.ok) {
        const msg =
          parsed.error === 'no_grbl_settings'
            ? t('dialog.device_settings.grbl_editor.import_no_settings')
            : t('dialog.device_settings.grbl_editor.import_invalid');
        setSaveError(msg);
        useNotificationStore.getState().push(msg, 'error');
        return;
      }
      const nextStaged = { ...staged };
      let stagedCount = 0;
      for (const [key, val] of Object.entries(parsed.settings)) {
        const live = settings[key] ?? '';
        if (!sameGrblNumericValue(live, val)) {
          nextStaged[key] = val;
          stagedCount += 1;
        }
      }
      setStaged(nextStaged);
      setSaveError(null);
      const msg =
        stagedCount > 0
          ? t('dialog.device_settings.grbl_editor.import_staged', { count: stagedCount })
          : t('dialog.device_settings.grbl_editor.import_no_changes');
      setStatusNotice(msg);
    } catch (err) {
      const msg = formatErrorMessage(err);
      setSaveError(msg);
      useNotificationStore.getState().push(msg, 'error');
    }
  };

  const handleRestoreBackup = (backupId: string) => {
    if (!backupId) return;
    const found = backups.find((item) => item.id === backupId);
    if (!found) return;
    const nextStaged: Record<string, string> = {};
    let stagedCount = 0;
    for (const [key, val] of Object.entries(found.settings)) {
      const live = settings[key] ?? '';
      if (!sameGrblNumericValue(live, val)) {
        nextStaged[key] = val;
        stagedCount += 1;
      }
    }
    setStaged(nextStaged);
    setSaveError(null);
    setStatusNotice(
      stagedCount > 0
        ? t('dialog.device_settings.grbl_editor.backup_staged', { count: stagedCount })
        : t('dialog.device_settings.grbl_editor.import_no_changes'),
    );
  };

  const openCalibration = (key: string) => {
    setCalibratingKey((current) => (current === key ? null : key));
    setCalibrateRequested('100');
    setCalibrateMeasured('');
  };

  const allKeys = useMemo(() => {
    const keys = new Set<string>([...Object.keys(settings), ...Object.keys(staged)]);
    return [...keys].sort((a, b) => {
      const numA = parseGrblKeyNumber(a) ?? Number.MAX_SAFE_INTEGER;
      const numB = parseGrblKeyNumber(b) ?? Number.MAX_SAFE_INTEGER;
      return numA - numB || a.localeCompare(b, undefined, { numeric: true });
    });
  }, [settings, staged]);

  const groupedRows = useMemo(() => {
    const query = searchQuery.trim().toLowerCase();
    const map: Record<GrblSettingGroupId, { key: string; meta: GrblSettingMetadata; label: string }[]> = {
      laser_spindle: [],
      motion_speeds: [],
      steps_per_mm: [],
      homing_limits: [],
      step_dir_polarity: [],
      extended: [],
    };
    for (const key of allKeys) {
      const meta = getGrblSettingMetadata(key);
      const label =
        meta.group === 'extended'
          ? t(meta.labelKey, { key })
          : t(meta.labelKey);
      if (query) {
        const haystack = `${key} ${label} ${meta.unit ?? ''}`.toLowerCase();
        if (!haystack.includes(query)) continue;
      }
      map[meta.group].push({ key, meta, label });
    }
    return map;
  }, [allKeys, searchQuery, t]);

  const toggleGroup = (group: GrblSettingGroupId) => {
    setCollapsedGroups((prev) => ({ ...prev, [group]: !prev[group] }));
  };

  const renderCalibrationHelper = (key: string, axis: 'X' | 'Y' | 'Z') => {
    const currentNum = Number(effectiveValue(key));
    const reqNum = Number(calibrateRequested);
    const measNum = Number(calibrateMeasured);
    const hasMeasured = calibrateMeasured.trim() !== '';
    const result = hasMeasured
      ? calculateCalibratedStepsPerMm(currentNum, reqNum, measNum)
      : null;

    const reasonMessage = (reason: Extract<typeof result, { ok: false }>['reason']): string => {
      switch (reason) {
        case 'invalid_current':
          return t('dialog.device_settings.grbl_editor.calibrate_err_current');
        case 'invalid_distance':
          return t('dialog.device_settings.grbl_editor.calibrate_err_distance');
        case 'ratio_out_of_bounds':
          return t('dialog.device_settings.grbl_editor.calibrate_err_ratio');
        case 'steps_out_of_bounds':
          return t('dialog.device_settings.grbl_editor.calibrate_err_steps');
      }
    };

    return (
      <div
        data-testid={`grbl-calibrate-panel-${key}`}
        className="mt-1.5 rounded-bb-control border border-bb-accent/35 bg-bb-surface-2/70 p-2.5 text-label"
      >
        <div className="mb-2 flex items-center justify-between gap-2 font-medium text-bb-text">
          <span>
            {t('dialog.device_settings.grbl_editor.calibrate_title', { axis, key })}
          </span>
        </div>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <label className="flex flex-col gap-1 text-hint text-bb-text-muted">
            <span>{t('dialog.device_settings.grbl_editor.calibrate_requested')}</span>
            <input
              type="number"
              min="0.1"
              step="any"
              value={calibrateRequested}
              data-testid={`grbl-calibrate-requested-${key}`}
              onChange={(e) => setCalibrateRequested(e.target.value)}
              className={`${dialogControlClassName} w-full font-mono tabular-nums`}
            />
          </label>
          <label className="flex flex-col gap-1 text-hint text-bb-text-muted">
            <span>{t('dialog.device_settings.grbl_editor.calibrate_measured')}</span>
            <input
              type="number"
              min="0.1"
              step="any"
              value={calibrateMeasured}
              data-testid={`grbl-calibrate-measured-${key}`}
              onChange={(e) => setCalibrateMeasured(e.target.value)}
              className={`${dialogControlClassName} w-full font-mono tabular-nums`}
            />
          </label>
        </div>
        {result && result.ok && (
          <div className="mt-2 text-hint text-bb-text" data-testid={`grbl-calibrate-preview-${key}`}>
            {t('dialog.device_settings.grbl_editor.calibrate_preview', {
              current: effectiveValue(key),
              next: String(result.newStepsPerMm),
            })}
          </div>
        )}
        {result && !result.ok && (
          <div className="mt-2 text-hint text-bb-error-fg" role="alert" data-testid={`grbl-calibrate-error-${key}`}>
            {reasonMessage(result.reason)}
          </div>
        )}
        <div className="mt-2 flex justify-end gap-1.5">
          <DialogButton tone={DIALOG_TONE.quiet} onClick={() => setCalibratingKey(null)}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.primary}
            data-testid={`grbl-calibrate-stage-${key}`}
            disabled={!result || !result.ok}
            onClick={() => {
              if (!result || !result.ok) return;
              stageValue(key, String(result.newStepsPerMm));
              setCalibratingKey(null);
            }}
          >
            {t('dialog.device_settings.grbl_editor.calibrate_stage')}
          </DialogButton>
        </div>
      </div>
    );
  };

  return (
    <div className="px-3" data-testid="grbl-tab">
      {loading ? (
        <div className="pt-4 text-center text-label text-bb-text-muted">
          {t('dialog.device_settings.loading_grbl')}
        </div>
      ) : loadError ? (
        <div className="pt-4 text-center text-label text-bb-error-fg" data-testid="grbl-error">
          {loadError}
        </div>
      ) : allKeys.length === 0 ? (
        <div className="pt-2">
          <EmptyState title={t('dialog.device_settings.no_grbl_settings')} />
        </div>
      ) : (
        <div className="space-y-2.5">
          {/* Safety & drift notices */}
          {showLaserModeWarning && (
            <DialogNotice
              tone={DIALOG_TONE.warning}
              role="alert"
              icon={<TriangleAlert size={14} aria-hidden />}
              testId="grbl-laser-mode-warning"
              actions={
                effectiveLaserMode !== 1 ? (
                  <DialogButton
                    tone={DIALOG_TONE.primary}
                    data-testid="grbl-stage-laser-mode-btn"
                    onClick={() => stageValue('$32', '1')}
                  >
                    {t('dialog.device_settings.grbl_editor.stage_laser_mode_on')}
                  </DialogButton>
                ) : undefined
              }
            >
              {t('dialog.device_settings.grbl_editor.laser_mode_off_warning')}
            </DialogNotice>
          )}

          {sValueMismatch && activeProfile && positiveLiveSValueMax !== null && (
            <DialogNotice
              tone={DIALOG_TONE.warning}
              icon={<TriangleAlert size={14} aria-hidden />}
              testId="grbl-s-value-mismatch"
              actions={
                <DialogButton
                  tone={DIALOG_TONE.primary}
                  data-testid="grbl-sync-s-value-btn"
                  disabled={syncSValueBusy}
                  onClick={() => void handleSyncSValueOnly()}
                >
                  {t('dialog.device_settings.grbl_editor.sync_s_value_button')}
                </DialogButton>
              }
            >
              {t('dialog.device_settings.grbl_editor.s_value_mismatch_warning', {
                live: Math.round(positiveLiveSValueMax),
                profile: Math.round(activeProfile.s_value_max),
              })}
            </DialogNotice>
          )}

          {runtimeControllerModel === 'fluid_nc' && (
            <DialogNotice tone={DIALOG_TONE.info} testId="grbl-fluidnc-notice">
              {t('dialog.device_settings.grbl_editor.fluidnc_yaml_notice')}
            </DialogNotice>
          )}

          {saveError && (
            <DialogNotice tone={DIALOG_TONE.error} role="alert" testId="grbl-save-error">
              {saveError}
            </DialogNotice>
          )}

          {statusNotice && !saveError && (
            <DialogNotice tone={DIALOG_TONE.success} testId="grbl-status-notice">
              {statusNotice}
            </DialogNotice>
          )}

          {/* Apply live GRBL values to active profile */}
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-bb-control bg-bb-surface p-2.5 text-label text-bb-text-muted shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]">
            <span className="min-w-0 flex-1">{t('dialog.device_settings.apply_live_grbl_help')}</span>
            <DialogButton
              tone={DIALOG_TONE.primary}
              disabled={!canApplyToProfile || profileApplyBusy}
              onClick={() => void handleApplyToProfile()}
            >
              {t('dialog.device_settings.apply_to_active_profile')}
            </DialogButton>
          </div>

          {/* Search, Export/Import, Backup Restore & Refresh toolbar */}
          <div className="flex flex-wrap items-center gap-1.5">
            <div className="relative min-w-[11rem] flex-1">
              <Search
                size={13}
                aria-hidden
                className="pointer-events-none absolute left-2 top-1/2 -translate-y-1/2 text-bb-text-muted"
              />
              <input
                type="search"
                value={searchQuery}
                data-testid="grbl-search-input"
                aria-label={t('dialog.device_settings.grbl_editor.search_placeholder')}
                placeholder={t('dialog.device_settings.grbl_editor.search_placeholder')}
                onChange={(e) => setSearchQuery(e.target.value)}
                className={`${dialogControlClassName} w-full pl-7`}
              />
            </div>
            <DialogButton
              icon={<Download size={13} aria-hidden />}
              data-testid="grbl-export-btn"
              onClick={handleExportJson}
            >
              {t('dialog.device_settings.grbl_editor.export_json')}
            </DialogButton>
            <DialogButton
              icon={<Upload size={13} aria-hidden />}
              data-testid="grbl-import-btn"
              onClick={() => fileInputRef.current?.click()}
            >
              {t('dialog.device_settings.grbl_editor.import_file')}
            </DialogButton>
            <input
              ref={fileInputRef}
              type="file"
              accept=".json,.lbset,.txt"
              className="hidden"
              data-testid="grbl-import-file-input"
              onChange={(e) => void handleImportFileChange(e)}
            />
            {backups.length > 0 && (
              <select
                aria-label={t('dialog.device_settings.grbl_editor.restore_backup')}
                data-testid="grbl-backup-select"
                defaultValue=""
                onChange={(e) => {
                  const id = e.target.value;
                  e.target.value = '';
                  handleRestoreBackup(id);
                }}
                className={`${dialogControlClassName} max-w-[13rem]`}
              >
                <option value="">
                  {t('dialog.device_settings.grbl_editor.restore_backup_placeholder', {
                    count: backups.length,
                  })}
                </option>
                {backups.map((backup) => (
                  <option key={backup.id} value={backup.id}>
                    {formatBackupTimestamp(backup.created_at)}
                    {backup.profile_name ? ` — ${backup.profile_name}` : ''}
                  </option>
                ))}
              </select>
            )}
            <DialogButton
              icon={<RefreshCw size={13} aria-hidden />}
              data-testid="grbl-refresh-btn"
              disabled={writing}
              onClick={() => fetchSettings()}
            >
              {t('dialog.device_settings.refresh')}
            </DialogButton>
          </div>

          {/* Staged diff summary + explicit Write / Revert */}
          {diffs.length > 0 && (
            <div
              data-testid="grbl-staged-diff"
              className="space-y-2 rounded-bb-control border border-bb-accent/45 bg-bb-accent/[0.06] p-2.5 text-label"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-medium text-bb-text">
                  {t('dialog.device_settings.grbl_editor.staged_summary', { count: diffs.length })}
                </span>
                <div className="flex items-center gap-1.5">
                  <DialogButton
                    tone={DIALOG_TONE.secondary}
                    icon={<RotateCcw size={13} aria-hidden />}
                    data-testid="grbl-revert-btn"
                    disabled={writing}
                    onClick={handleRevertAll}
                  >
                    {t('dialog.device_settings.grbl_editor.revert')}
                  </DialogButton>
                  <DialogButton
                    tone={DIALOG_TONE.primary}
                    data-testid="grbl-write-btn"
                    disabled={writing || writeBlocked}
                    onClick={() => void handleWriteStaged()}
                  >
                    {writing
                      ? t('dialog.device_settings.grbl_editor.writing')
                      : t('dialog.device_settings.grbl_editor.write_changes', {
                          count: diffs.length,
                        })}
                  </DialogButton>
                </div>
              </div>
              {writeBlocked && (
                <div className="text-hint text-bb-warning-fg" data-testid="grbl-write-blocked">
                  {t('dialog.device_settings.grbl_editor.write_blocked_state')}
                </div>
              )}
              <ul className="space-y-0.5 font-mono text-hint">
                {diffs.map((diff) => (
                  <li key={diff.key} className="flex items-center gap-2">
                    <span className="font-semibold text-bb-text">{diff.key}</span>
                    <span className="text-bb-text-muted">{diff.oldValue || '—'}</span>
                    <span className="text-bb-text-muted" aria-hidden>
                      →
                    </span>
                    <span
                      className={
                        diff.numericValue === null
                          ? 'font-semibold text-bb-error-fg'
                          : 'font-semibold text-bb-accent'
                      }
                    >
                      {diff.newValue || '—'}
                    </span>
                  </li>
                ))}
              </ul>
              <div className="text-hint text-bb-text-muted">
                {t('dialog.device_settings.grbl_editor.auto_backup_note')}
              </div>
            </div>
          )}

          {/* Collapsible grouped sections */}
          <div className="space-y-2">
            {GRBL_GROUP_ORDER.map((groupId) => {
              const rows = groupedRows[groupId];
              if (rows.length === 0) return null;
              const isCollapsed = collapsedGroups[groupId] === true;
              const dirtyInGroup = rows.filter((row) => row.key in staged).length;
              return (
                <section
                  key={groupId}
                  data-testid={`grbl-group-${groupId}`}
                  className="overflow-hidden rounded-bb-control border border-bb-border bg-bb-surface/50"
                >
                  <button
                    type="button"
                    aria-expanded={!isCollapsed}
                    data-testid={`grbl-group-toggle-${groupId}`}
                    onClick={() => toggleGroup(groupId)}
                    className="flex w-full items-center justify-between gap-2 bg-bb-surface px-2.5 py-1.5 text-left text-label font-medium text-bb-text transition-colors hover:bg-bb-hover"
                  >
                    <span className="flex items-center gap-1.5">
                      {isCollapsed ? (
                        <ChevronRight size={14} aria-hidden />
                      ) : (
                        <ChevronDown size={14} aria-hidden />
                      )}
                      <span>{t(GRBL_GROUP_TITLE_KEYS[groupId])}</span>
                    </span>
                    <span className="flex items-center gap-1.5 text-hint tabular-nums text-bb-text-muted">
                      {dirtyInGroup > 0 && (
                        <span className="rounded bg-bb-accent/15 px-1.5 py-0.5 font-medium text-bb-accent">
                          {dirtyInGroup}
                        </span>
                      )}
                      <span>{rows.length}</span>
                    </span>
                  </button>

                  {!isCollapsed && (
                    <div className="divide-y divide-bb-border/80 border-t border-bb-border">
                      {rows.map(({ key, meta, label }) => {
                        const value = effectiveValue(key);
                        const isDirty = key in staged;
                        return (
                          <div
                            key={key}
                            data-testid="grbl-setting-row"
                            data-key={key}
                            data-dirty={isDirty ? 'true' : 'false'}
                            className={`px-2.5 py-1.5 text-label ${
                              isDirty ? 'bg-bb-accent/[0.06]' : ''
                            }`}
                          >
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <div className="flex min-w-0 flex-1 items-center gap-2">
                                <span className="w-12 shrink-0 font-mono text-bb-text-muted">
                                  {key}
                                </span>
                                <span className="min-w-0 truncate text-bb-text">{label}</span>
                                {meta.unit && (
                                  <span className="shrink-0 text-hint text-bb-text-muted">
                                    ({meta.unit})
                                  </span>
                                )}
                              </div>

                              <div className="flex shrink-0 items-center gap-1.5">
                                {meta.kind === 'boolean' ? (
                                  <label className="flex cursor-pointer items-center gap-1.5 font-mono text-hint text-bb-text">
                                    <input
                                      type="checkbox"
                                      aria-label={`${key} ${label}`}
                                      checked={Number(value) !== 0 && value.trim() !== ''}
                                      disabled={writing}
                                      onChange={(e) => stageValue(key, e.target.checked ? '1' : '0')}
                                      className="h-3.5 w-3.5 accent-bb-accent"
                                    />
                                    <span className="w-4 text-right tabular-nums">
                                      {Number(value) !== 0 && value.trim() !== '' ? '1' : '0'}
                                    </span>
                                  </label>
                                ) : meta.kind === 'bitmask' && meta.bits ? (
                                  <div className="flex flex-wrap items-center gap-2">
                                    {meta.bits.map((bitDef) => {
                                      const bitLabel = t(bitDef.labelKey);
                                      return (
                                        <label
                                          key={bitDef.bit}
                                          className="flex cursor-pointer items-center gap-1 text-hint text-bb-text"
                                        >
                                          <input
                                            type="checkbox"
                                            aria-label={`${key} ${bitLabel}`}
                                            checked={isBitmaskBitSet(value, bitDef.bit)}
                                            disabled={writing}
                                            onChange={(e) =>
                                              stageValue(
                                                key,
                                                toggleBitmaskBit(value, bitDef.bit, e.target.checked),
                                              )
                                            }
                                            className="h-3.5 w-3.5 accent-bb-accent"
                                          />
                                          <span>{bitLabel}</span>
                                        </label>
                                      );
                                    })}
                                    <span
                                      className="min-w-[2rem] rounded bg-bb-surface-2 px-1.5 py-0.5 text-right font-mono text-hint tabular-nums text-bb-text-muted"
                                      data-testid={`grbl-bitmask-value-${key}`}
                                    >
                                      {value || '0'}
                                    </span>
                                  </div>
                                ) : (
                                  <div className="flex items-center gap-1.5">
                                    <input
                                      type="text"
                                      inputMode="decimal"
                                      aria-label={`${key} ${label}`}
                                      value={value}
                                      disabled={writing}
                                      onChange={(e) => stageValue(key, e.target.value)}
                                      className={`${dialogControlClassName} w-24 text-right font-mono tabular-nums`}
                                    />
                                    {meta.calibratableAxis && (
                                      <DialogButton
                                        tone={DIALOG_TONE.quiet}
                                        icon={<Ruler size={12} aria-hidden />}
                                        data-testid={`grbl-calibrate-${key}`}
                                        disabled={writing}
                                        onClick={() => openCalibration(key)}
                                      >
                                        {t('dialog.device_settings.grbl_editor.calibrate_button')}
                                      </DialogButton>
                                    )}
                                  </div>
                                )}

                                {isDirty && (
                                  <button
                                    type="button"
                                    title={t('dialog.device_settings.grbl_editor.revert_row')}
                                    aria-label={`${t('dialog.device_settings.grbl_editor.revert_row')} ${key}`}
                                    onClick={() => stageValue(key, settings[key] ?? '')}
                                    className="rounded p-1 text-bb-text-muted hover:bg-bb-hover hover:text-bb-text"
                                  >
                                    <RotateCcw size={12} aria-hidden />
                                  </button>
                                )}
                              </div>
                            </div>

                            {meta.calibratableAxis &&
                              calibratingKey === key &&
                              renderCalibrationHelper(key, meta.calibratableAxis)}
                          </div>
                        );
                      })}
                    </div>
                  )}
                </section>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
