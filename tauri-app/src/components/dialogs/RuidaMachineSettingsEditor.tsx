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
import type { RuidaSettingValue } from '../../types/machine';
import { DialogButton, DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { Select } from '../shared/Select';
import { TextInput } from '../shared/TextInput';
import { EmptyState } from '../shared/EmptyState';
import {
  applyReturnPositionMode,
  buildRuidaExportDocument,
  calculateCalibratedRuidaStepLengthUm,
  computeRuidaStagedDiffs,
  extractReturnPositionMode,
  formatRuidaNumericDisplay,
  isRuidaBitSet,
  loadRuidaBackups,
  parseRuidaSettingsImport,
  RETURN_MODE_ABSOLUTE,
  RETURN_MODE_NONE,
  RETURN_MODE_ORIGIN,
  RUIDA_AXIS_CONTROL_BITS,
  RUIDA_PARAM_LABEL_KEYS,
  saveRuidaAutoBackup,
  toggleRuidaBit,
  type RuidaBackupSnapshot,
  type RuidaReturnPositionMode,
} from './ruidaSettingsMetadata';

function formatErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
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

export function RuidaMachineSettingsEditor() {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const sessionState = useMachineStore((s) => s.sessionState);

  const [settings, setSettings] = useState<RuidaSettingValue[]>([]);
  const [stagedInputs, setStagedInputs] = useState<Record<number, string>>({});
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [statusNotice, setStatusNotice] = useState<string | null>(null);
  const [writing, setWriting] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [userCollapsed, setUserCollapsed] = useState(false);
  // Vendor settings stay collapsed by default behind an explicit caution banner.
  const [vendorCollapsed, setVendorCollapsed] = useState(true);
  const [backups, setBackups] = useState<RuidaBackupSnapshot[]>(() => loadRuidaBackups());

  // Inline axis calibration for X (0x0021) and Y (0x0031) step length (µm)
  const [calibratingAddress, setCalibratingAddress] = useState<number | null>(null);
  const [calibrateRequested, setCalibrateRequested] = useState('100');
  const [calibrateMeasured, setCalibrateMeasured] = useState('');

  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const connectedPort = useMachineStore((s) => s.connectedPort);
  const readGeneration = useRef<symbol | null>(null);
  const fetchSettings = useCallback((writeError: string | null = null) => {
    const generation = Symbol();
    readGeneration.current = generation;
    setLoading(true);
    setLoadError(null);
    machineService
      .readRuidaSettings()
      .then((loaded) => {
        if (generation !== readGeneration.current) return;
        setSettings(Array.isArray(loaded) ? loaded : []);
        setStagedInputs({});
        setSaveError(writeError);
        setLoading(false);
      })
      .catch((err) => {
        if (generation !== readGeneration.current) return;
        setSettings([]);
        setLoadError(formatErrorMessage(err));
        setLoading(false);
      });
  }, []);

  useEffect(() => {
    fetchSettings();
    return () => { readGeneration.current = null; };
  }, [fetchSettings, activeProfileId, connectedPort]);

  const activeProfile = activeProfileId
    ? profiles.find((profile) => profile.id === activeProfileId) ?? null
    : null;

  const effectiveInputValue = useCallback(
    (setting: RuidaSettingValue): string => {
      if (setting.address in stagedInputs) {
        return stagedInputs[setting.address];
      }
      if (setting.value_kind === 'number') {
        return formatRuidaNumericDisplay(setting, setting.raw_value);
      }
      return String(setting.raw_value);
    },
    [stagedInputs],
  );

  const effectiveRawValue = useCallback(
    (setting: RuidaSettingValue): number => {
      if (!(setting.address in stagedInputs)) return setting.raw_value;
      const parsed = Number(stagedInputs[setting.address].trim());
      return Number.isFinite(parsed) ? Math.trunc(parsed) : setting.raw_value;
    },
    [stagedInputs],
  );

  const stageNumericInput = useCallback((setting: RuidaSettingValue, nextDisplay: string) => {
    setSaveError(null);
    setStagedInputs((prev) => {
      const liveDisplay = formatRuidaNumericDisplay(setting, setting.raw_value);
      if (nextDisplay.trim() === liveDisplay) {
        if (!(setting.address in prev)) return prev;
        const copy = { ...prev };
        delete copy[setting.address];
        return copy;
      }
      return { ...prev, [setting.address]: nextDisplay };
    });
  }, []);

  const stageRawValue = useCallback((setting: RuidaSettingValue, nextRaw: number) => {
    setSaveError(null);
    setStagedInputs((prev) => {
      if (nextRaw === setting.raw_value) {
        if (!(setting.address in prev)) return prev;
        const copy = { ...prev };
        delete copy[setting.address];
        return copy;
      }
      const nextText =
        setting.value_kind === 'number'
          ? formatRuidaNumericDisplay(setting, nextRaw)
          : String(nextRaw);
      return { ...prev, [setting.address]: nextText };
    });
  }, []);

  const diffs = useMemo(
    () => computeRuidaStagedDiffs(settings, stagedInputs),
    [settings, stagedInputs],
  );
  const writeBlocked =
    sessionState !== 'ready' || loading || writing;

  const labelForSetting = useCallback(
    (setting: RuidaSettingValue): string => {
      const key = RUIDA_PARAM_LABEL_KEYS[setting.key];
      return key ? t(key) : setting.key;
    },
    [t],
  );

  const formatDiffValue = useCallback(
    (setting: RuidaSettingValue, raw: number): string => {
      if (setting.value_kind === 'return_position') {
        const mode = extractReturnPositionMode(raw);
        return t(`dialog.device_settings.ruida_editor.return_${mode}`);
      }
      if (setting.value_kind === 'axis_control_bitmask') {
        return `0x${raw.toString(16).toUpperCase().padStart(4, '0')}`;
      }
      const formatted = formatRuidaNumericDisplay(setting, raw);
      return setting.unit ? `${formatted} ${setting.unit}` : formatted;
    },
    [t],
  );

  const handleRevertAll = () => {
    setStagedInputs({});
    setSaveError(null);
    setStatusNotice(null);
    setCalibratingAddress(null);
  };

  const handleWriteStaged = async () => {
    if (diffs.length === 0 || writeBlocked) return;
    const invalidDiff = diffs.find((diff) => diff.newRaw === null);
    if (invalidDiff) {
      const msg = t('dialog.device_settings.ruida_editor.invalid_value_bounds', {
        id: invalidDiff.setting.id,
        min: invalidDiff.setting.min_display,
        max: invalidDiff.setting.max_display,
      });
      setSaveError(msg);
      useNotificationStore.getState().push(msg, 'error');
      return;
    }

    setWriting(true);
    setSaveError(null);
    setStatusNotice(null);

    // Always capture an automatic rolling pre-write JSON backup before mutating EEPROM.
    try {
      const updatedBackups = saveRuidaAutoBackup(
        settings,
        activeProfile?.id ?? null,
        activeProfile?.name ?? null,
      );
      setBackups(updatedBackups);
    } catch {
      setSaveError(t('dialog.device_settings.settings_backup_failed'));
      setWriting(false);
      return;
    }

    const generation = readGeneration.current;
    try {
      const result = await machineService.writeRuidaSettings(
        diffs.map((diff) => ({
          address: diff.setting.address,
          raw_value: diff.newRaw!,
        })),
      );
      if (generation !== readGeneration.current) return;
      const writtenMap = new Map(result.written.map((item) => [item.address, item]));
      setSettings((prev) => prev.map((item) => writtenMap.get(item.address) ?? item));
      setStagedInputs({});
      setCalibratingAddress(null);
      const msg = t('dialog.device_settings.ruida_editor.write_success', {
        count: result.total_written,
      });
      setStatusNotice(msg);
      useNotificationStore.getState().push(msg, 'success');
    } catch (err) {
      const msg = formatErrorMessage(err);
      useNotificationStore.getState().push(msg, 'error');
      if (generation === readGeneration.current) {
        // A batch can fail after an earlier register was already written.
        setStagedInputs({});
        setCalibratingAddress(null);
        fetchSettings(msg);
      }
    } finally {
      setWriting(false);
    }
  };

  const handleExportJson = () => {
    const doc = buildRuidaExportDocument(settings, activeProfile?.name ?? null);
    const stamp = doc.exported_at.replace(/[:.]/g, '-');
    triggerJsonDownload(`ruida-settings-${stamp}.json`, JSON.stringify(doc, null, 2));
    const msg = t('dialog.device_settings.ruida_editor.export_success');
    setStatusNotice(msg);
    useNotificationStore.getState().push(msg, 'success');
  };

  const handleImportFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = '';
    if (!file) return;
    try {
      const text = await file.text();
      const parsed = parseRuidaSettingsImport(text, settings);
      if (!parsed.ok) {
        const msg =
          parsed.error === 'no_allowlisted_settings'
            ? t('dialog.device_settings.ruida_editor.import_no_settings')
            : t('dialog.device_settings.ruida_editor.import_invalid');
        setSaveError(msg);
        useNotificationStore.getState().push(msg, 'error');
        return;
      }
      const nextStaged = { ...stagedInputs };
      let stagedCount = 0;
      for (const setting of settings) {
        const importedRaw = parsed.rawByAddress[setting.address];
        if (importedRaw === undefined || importedRaw === setting.raw_value) continue;
        nextStaged[setting.address] =
          setting.value_kind === 'number'
            ? formatRuidaNumericDisplay(setting, importedRaw)
            : String(importedRaw);
        stagedCount += 1;
      }
      setStagedInputs(nextStaged);
      setSaveError(null);
      const msg =
        stagedCount > 0
          ? t('dialog.device_settings.ruida_editor.import_staged', { count: stagedCount })
          : t('dialog.device_settings.ruida_editor.import_no_changes');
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
    const byAddress = new Map(found.settings.map((entry) => [entry.address, entry.raw_value]));
    const nextStaged: Record<number, string> = {};
    let stagedCount = 0;
    for (const setting of settings) {
      const backupRaw = byAddress.get(setting.address);
      if (backupRaw === undefined || backupRaw === setting.raw_value) continue;
      nextStaged[setting.address] =
        setting.value_kind === 'number'
          ? formatRuidaNumericDisplay(setting, backupRaw)
          : String(backupRaw);
      stagedCount += 1;
    }
    setStagedInputs(nextStaged);
    setSaveError(null);
    setStatusNotice(
      stagedCount > 0
        ? t('dialog.device_settings.ruida_editor.backup_staged', { count: stagedCount })
        : t('dialog.device_settings.ruida_editor.import_no_changes'),
    );
  };

  const openCalibration = (address: number) => {
    setCalibratingAddress((current) => (current === address ? null : address));
    setCalibrateRequested('100');
    setCalibrateMeasured('');
  };

  const { userRows, vendorRows } = useMemo(() => {
    const query = searchQuery.trim().toLowerCase();
    const user: { setting: RuidaSettingValue; label: string }[] = [];
    const vendor: { setting: RuidaSettingValue; label: string }[] = [];
    for (const setting of settings) {
      const label = labelForSetting(setting);
      if (query) {
        const haystack = `${setting.id} ${setting.key} ${label} ${setting.unit ?? ''}`.toLowerCase();
        if (!haystack.includes(query)) continue;
      }
      if (setting.group === 'user') {
        user.push({ setting, label });
      } else {
        vendor.push({ setting, label });
      }
    }
    return { userRows: user, vendorRows: vendor };
  }, [labelForSetting, searchQuery, settings]);

  const renderCalibrationHelper = (setting: RuidaSettingValue) => {
    const axis = setting.calibratable_axis;
    if (!axis) return null;
    const currentDisplay = effectiveInputValue(setting);
    const currentUm = Number(currentDisplay);
    const reqNum = Number(calibrateRequested);
    const measNum = Number(calibrateMeasured);
    const hasMeasured = calibrateMeasured.trim() !== '';
    const result = hasMeasured
      ? calculateCalibratedRuidaStepLengthUm(currentUm, reqNum, measNum)
      : null;

    const reasonMessage = (reason: Extract<typeof result, { ok: false }>['reason']): string => {
      switch (reason) {
        case 'invalid_current':
          return t('dialog.device_settings.ruida_editor.calibrate_err_current');
        case 'invalid_distance':
          return t('dialog.device_settings.ruida_editor.calibrate_err_distance');
        case 'ratio_out_of_bounds':
          return t('dialog.device_settings.ruida_editor.calibrate_err_ratio');
        case 'step_out_of_bounds':
          return t('dialog.device_settings.ruida_editor.calibrate_err_step');
      }
    };

    return (
      <div
        data-testid={`ruida-calibrate-panel-${setting.id}`}
        className="mt-1.5 rounded-bb-control border border-bb-accent/35 bg-bb-surface-2/70 p-2.5 text-label"
      >
        <div className="mb-2 flex items-center justify-between gap-2 font-medium text-bb-text">
          <span>
            {t('dialog.device_settings.ruida_editor.calibrate_title', {
              axis,
              id: setting.id,
            })}
          </span>
        </div>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <TextInput
            stacked
            label={t('dialog.device_settings.ruida_editor.calibrate_requested')}
            type="number"
            min={0.1}
            step="any"
            value={calibrateRequested}
            data-testid={`ruida-calibrate-requested-${setting.id}`}
            onChange={setCalibrateRequested}
          />
          <TextInput
            stacked
            label={t('dialog.device_settings.ruida_editor.calibrate_measured')}
            type="number"
            min={0.1}
            step="any"
            value={calibrateMeasured}
            data-testid={`ruida-calibrate-measured-${setting.id}`}
            onChange={setCalibrateMeasured}
          />
        </div>
        {result && result.ok && (
          <div
            className="mt-2 text-hint text-bb-text"
            data-testid={`ruida-calibrate-preview-${setting.id}`}
          >
            {t('dialog.device_settings.ruida_editor.calibrate_preview', {
              current: currentDisplay,
              next: String(result.newStepLengthUm),
            })}
          </div>
        )}
        {result && !result.ok && (
          <div
            className="mt-2 text-hint text-bb-error-fg"
            role="alert"
            data-testid={`ruida-calibrate-error-${setting.id}`}
          >
            {reasonMessage(result.reason)}
          </div>
        )}
        <div className="mt-2 flex justify-end gap-1.5">
          <DialogButton tone={DIALOG_TONE.quiet} onClick={() => setCalibratingAddress(null)}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.primary}
            data-testid={`ruida-calibrate-stage-${setting.id}`}
            disabled={!result || !result.ok}
            onClick={() => {
              if (!result || !result.ok) return;
              stageRawValue(setting, result.newRaw);
              setCalibratingAddress(null);
            }}
          >
            {t('dialog.device_settings.ruida_editor.calibrate_stage')}
          </DialogButton>
        </div>
      </div>
    );
  };

  const renderSettingRow = (setting: RuidaSettingValue, label: string) => {
    const isDirty = setting.address in stagedInputs;
    const rawValue = effectiveRawValue(setting);
    return (
      <div
        key={setting.id}
        data-testid="ruida-setting-row"
        data-address={setting.id}
        data-dirty={isDirty ? 'true' : 'false'}
        className={`px-2.5 py-1.5 text-label ${isDirty ? 'bg-bb-accent/[0.06]' : ''}`}
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <span className="w-16 shrink-0 font-mono text-hint text-bb-text-muted">
              {setting.id}
            </span>
            <span className="min-w-0 truncate text-bb-text">{label}</span>
            {setting.unit && (
              <span className="shrink-0 text-hint text-bb-text-muted">({setting.unit})</span>
            )}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            {setting.value_kind === 'return_position' ? (
              <Select
                hideLabel
                label={label}
                testId={`ruida-select-${setting.id}`}
                value={extractReturnPositionMode(rawValue)}
                onChange={(mode) =>
                  stageRawValue(
                    setting,
                    applyReturnPositionMode(rawValue, mode as RuidaReturnPositionMode),
                  )
                }
                options={[
                  {
                    value: RETURN_MODE_ORIGIN,
                    label: t('dialog.device_settings.ruida_editor.return_origin'),
                  },
                  {
                    value: RETURN_MODE_NONE,
                    label: t('dialog.device_settings.ruida_editor.return_no_return'),
                  },
                  {
                    value: RETURN_MODE_ABSOLUTE,
                    label: t('dialog.device_settings.ruida_editor.return_absolute_origin'),
                  },
                ]}
              />
            ) : setting.value_kind === 'axis_control_bitmask' ? (
              <div className="flex flex-wrap items-center gap-2">
                {RUIDA_AXIS_CONTROL_BITS.map((bitDef) => (
                  <label
                    key={bitDef.bit}
                    className="inline-flex cursor-pointer items-center gap-1 text-hint text-bb-text"
                  >
                    <input type="checkbox"
                      checked={isRuidaBitSet(rawValue, bitDef.bit)}
                      data-testid={`ruida-bit-${setting.id}-${bitDef.bit}`}
                      onChange={(e) =>
                        stageRawValue(setting, toggleRuidaBit(rawValue, bitDef.bit, e.target.checked))
                      }
                    />
                    <span>{t(bitDef.labelKey)}</span>
                  </label>
                ))}
              </div>
            ) : (
              <>
                <TextInput
                  labelHidden
                  label={label}
                  type="number"
                  step={setting.scale > 1 ? 0.001 : 1}
                  value={effectiveInputValue(setting)}
                  data-testid={`ruida-input-${setting.id}`}
                  onChange={(next) => stageNumericInput(setting, next)}
                  inputWidthClassName="w-28 text-right font-mono tabular-nums"
                />
                {setting.calibratable_axis && (
                  <DialogButton
                    tone={DIALOG_TONE.secondary}
                    icon={<Ruler size={12} aria-hidden />}
                    data-testid={`ruida-calibrate-btn-${setting.id}`}
                    onClick={() => openCalibration(setting.address)}
                  >
                    {t('dialog.device_settings.ruida_editor.calibrate_button')}
                  </DialogButton>
                )}
              </>
            )}

            {isDirty && (
              <IconButton
                size="sm"
                label={t('dialog.device_settings.ruida_editor.revert_row')}
                icon={<RotateCcw size={12} aria-hidden />}
                onClick={() =>
                  setStagedInputs((prev) => {
                    const copy = { ...prev };
                    delete copy[setting.address];
                    return copy;
                  })
                }
              />
            )}
          </div>
        </div>
        {calibratingAddress === setting.address && renderCalibrationHelper(setting)}
      </div>
    );
  };

  return (
    <div className="px-3" data-testid="ruida-settings-tab">
      {loading ? (
        <div className="pt-4 text-center text-label text-bb-text-muted">
          {t('dialog.device_settings.ruida_editor.loading')}
        </div>
      ) : loadError ? (
        <div className="pt-4 text-center text-label text-bb-error-fg" data-testid="ruida-settings-error">
          {loadError}
        </div>
      ) : settings.length === 0 ? (
        <div className="pt-2">
          <EmptyState title={t('dialog.device_settings.ruida_editor.no_settings')} />
        </div>
      ) : (
        <div className="space-y-2.5">
          {saveError && (
            <DialogNotice tone={DIALOG_TONE.error} role="alert" testId="ruida-save-error">
              {saveError}
            </DialogNotice>
          )}

          {statusNotice && !saveError && (
            <DialogNotice tone={DIALOG_TONE.success} testId="ruida-status-notice">
              {statusNotice}
            </DialogNotice>
          )}

          {/* Toolbar: Search, Export JSON, Import JSON/.lbset, Backups, Refresh */}
          <div className="flex flex-wrap items-center gap-1.5">
            <div className="relative min-w-[11rem] flex-1">
              <Search
                size={13}
                aria-hidden
                className="pointer-events-none absolute left-2 top-1/2 -translate-y-1/2 text-bb-text-muted"
              />
              <TextInput
                labelHidden
                type="search"
                value={searchQuery}
                data-testid="ruida-search-input"
                label={t('dialog.device_settings.ruida_editor.search_placeholder')}
                placeholder={t('dialog.device_settings.ruida_editor.search_placeholder')}
                onChange={setSearchQuery}
                inputWidthClassName="w-full pl-7"
              />
            </div>
            <DialogButton
              icon={<Download size={13} aria-hidden />}
              data-testid="ruida-export-btn"
              onClick={handleExportJson}
            >
              {t('dialog.device_settings.ruida_editor.export_json')}
            </DialogButton>
            <DialogButton
              icon={<Upload size={13} aria-hidden />}
              data-testid="ruida-import-btn"
              onClick={() => fileInputRef.current?.click()}
            >
              {t('dialog.device_settings.ruida_editor.import_file')}
            </DialogButton>
            <input type="file"
              ref={fileInputRef}
              accept=".json,.lbset"
              className="hidden"
              data-testid="ruida-import-file-input"
              onChange={(e) => void handleImportFileChange(e)}
            />
            {backups.length > 0 && (
              <Select
                hideLabel
                label={t('dialog.device_settings.ruida_editor.restore_backup')}
                testId="ruida-backup-select"
                value=""
                onChange={handleRestoreBackup}
                selectClassName="max-w-[13rem]"
                options={[
                  {
                    value: '',
                    label: t('dialog.device_settings.ruida_editor.restore_backup_placeholder', {
                      count: backups.length,
                    }),
                  },
                  ...backups.map((backup) => ({
                    value: backup.id,
                    label:
                      formatBackupTimestamp(backup.created_at) +
                      (backup.profile_name ? ` — ${backup.profile_name}` : ''),
                  })),
                ]}
              />
            )}
            <DialogButton
              icon={<RefreshCw size={13} aria-hidden />}
              data-testid="ruida-refresh-btn"
              disabled={writing}
              onClick={() => fetchSettings()}
            >
              {t('dialog.device_settings.refresh')}
            </DialogButton>
          </div>

          {/* Staged diff review + Write / Revert */}
          {diffs.length > 0 && (
            <div
              data-testid="ruida-staged-diff"
              className="space-y-2 rounded-bb-control border border-bb-accent/45 bg-bb-accent/[0.06] p-2.5 text-label"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-medium text-bb-text">
                  {t('dialog.device_settings.ruida_editor.staged_summary', {
                    count: diffs.length,
                  })}
                </span>
                <div className="flex items-center gap-1.5">
                  <DialogButton
                    tone={DIALOG_TONE.secondary}
                    icon={<RotateCcw size={13} aria-hidden />}
                    data-testid="ruida-revert-btn"
                    disabled={writing}
                    onClick={handleRevertAll}
                  >
                    {t('dialog.device_settings.ruida_editor.revert')}
                  </DialogButton>
                  <DialogButton
                    tone={DIALOG_TONE.primary}
                    data-testid="ruida-write-btn"
                    disabled={writeBlocked}
                    onClick={() => void handleWriteStaged()}
                  >
                    {writing
                      ? t('dialog.device_settings.ruida_editor.writing')
                      : t('dialog.device_settings.ruida_editor.write_changes', {
                          count: diffs.length,
                        })}
                  </DialogButton>
                </div>
              </div>
              {sessionState !== 'ready' && (
                <div className="text-hint text-bb-warning-fg" data-testid="ruida-write-blocked">
                  {t('dialog.device_settings.ruida_editor.write_blocked_state')}
                </div>
              )}
              <ul className="space-y-0.5 font-mono text-hint">
                {diffs.map((diff) => (
                  <li key={diff.setting.id} className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-bb-text">{diff.setting.id}</span>
                    <span className="text-bb-text-muted">{labelForSetting(diff.setting)}</span>
                    <span className="text-bb-text-muted">
                      {formatDiffValue(diff.setting, diff.oldRaw)}
                    </span>
                    <span className="text-bb-text-muted" aria-hidden>
                      →
                    </span>
                    <span
                      className={
                        diff.newRaw === null
                          ? 'font-semibold text-bb-error-fg'
                          : 'font-semibold text-bb-accent'
                      }
                    >
                      {diff.newRaw === null
                        ? diff.inputText || '—'
                        : formatDiffValue(diff.setting, diff.newRaw)}
                    </span>
                  </li>
                ))}
              </ul>
              <div className="text-hint text-bb-text-muted">
                {t('dialog.device_settings.ruida_editor.auto_backup_note')}
              </div>
            </div>
          )}

          {/* User Settings (expanded by default) */}
          {userRows.length > 0 && (
            <section
              data-testid="ruida-group-user"
              className="overflow-hidden rounded-bb-control border border-bb-border bg-bb-surface/50"
            >
              <Button
                tone="quiet"
                aria-expanded={!userCollapsed}
                data-testid="ruida-group-toggle-user"
                onClick={() => setUserCollapsed((prev) => !prev)}
                className="flex w-full items-center justify-between gap-2 bg-bb-surface px-2.5 py-1.5 text-left text-label font-medium text-bb-text transition-colors hover:bg-bb-hover"
              >
                <span className="flex items-center gap-1.5">
                  {userCollapsed ? (
                    <ChevronRight size={14} aria-hidden />
                  ) : (
                    <ChevronDown size={14} aria-hidden />
                  )}
                  <span>{t('dialog.device_settings.ruida_editor.group_user')}</span>
                </span>
                <span className="flex items-center gap-1.5 text-hint tabular-nums text-bb-text-muted">
                  <span>{userRows.length}</span>
                </span>
              </Button>
              {!userCollapsed && (
                <div className="divide-y divide-bb-border/80 border-t border-bb-border">
                  {userRows.map(({ setting, label }) => renderSettingRow(setting, label))}
                </div>
              )}
            </section>
          )}

          {/* Vendor Settings (collapsed by default behind explicit caution banner) */}
          {vendorRows.length > 0 && (
            <section
              data-testid="ruida-group-vendor"
              className="overflow-hidden rounded-bb-control border border-bb-warning-border/70 bg-bb-surface/50"
            >
              <Button
                tone="quiet"
                aria-expanded={!vendorCollapsed}
                data-testid="ruida-group-toggle-vendor"
                onClick={() => setVendorCollapsed((prev) => !prev)}
                className="flex w-full items-center justify-between gap-2 bg-bb-surface px-2.5 py-1.5 text-left text-label font-medium text-bb-text transition-colors hover:bg-bb-hover"
              >
                <span className="flex items-center gap-1.5">
                  {vendorCollapsed ? (
                    <ChevronRight size={14} aria-hidden />
                  ) : (
                    <ChevronDown size={14} aria-hidden />
                  )}
                  <TriangleAlert size={13} aria-hidden className="text-bb-warning-fg" />
                  <span>{t('dialog.device_settings.ruida_editor.group_vendor')}</span>
                </span>
                <span className="flex items-center gap-1.5 text-hint tabular-nums text-bb-text-muted">
                  <span>{vendorRows.length}</span>
                </span>
              </Button>

              <div className="border-t border-bb-border px-2.5 py-2">
                <DialogNotice
                  tone={DIALOG_TONE.warning}
                  icon={<TriangleAlert size={14} aria-hidden />}
                  testId="ruida-vendor-caution-banner"
                >
                  {t('dialog.device_settings.ruida_editor.vendor_caution')}
                </DialogNotice>
              </div>

              {!vendorCollapsed && (
                <div className="divide-y divide-bb-border/80 border-t border-bb-border">
                  {vendorRows.map(({ setting, label }) => renderSettingRow(setting, label))}
                </div>
              )}
            </section>
          )}
        </div>
      )}
    </div>
  );
}
