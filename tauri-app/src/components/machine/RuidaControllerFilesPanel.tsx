import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { HardDrive, Play, RefreshCw, Trash2, TriangleAlert, Upload } from '../../icons';
import { Button } from '../shared/Button';
import { Section } from '../shared/Panel';
import { Toggle } from '../shared/Toggle';
import { TextInput } from '../shared/TextInput';
import { MachineStateBanner } from './MachineStateBanner';
import { machineService } from '../../services/machineService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import {
  MAX_RUIDA_FILENAME_LENGTH,
  RUIDA_MAX_CONTROLLER_FILES,
  RUIDA_STORAGE_WARNING_THRESHOLD,
  isRuidaDuplicateFileError,
  sanitizeRuidaFilename,
  validateRuidaFilename,
} from '../../utils/ruidaFilename';
import type { JobProgress, RuidaStoredFileInfo } from '../../types/machine';

interface RuidaControllerFilesPanelProps {
  disabled?: boolean;
  refreshSignal?: number;
  onJobStarted: (progress: JobProgress) => void;
}

const CONFIRM_KIND_RUN = 'run' as const;
const CONFIRM_KIND_DELETE_SELECTED = 'delete_selected' as const;
const CONFIRM_KIND_CLEAR_ALL = 'clear_all' as const;

type PendingConfirmation =
  | { kind: typeof CONFIRM_KIND_RUN; file: RuidaStoredFileInfo }
  | { kind: typeof CONFIRM_KIND_DELETE_SELECTED; indices: number[] }
  | { kind: typeof CONFIRM_KIND_CLEAR_ALL; indices: number[] };

interface PendingRdUpload {
  path: string;
  name: string;
  overwrite: boolean;
  duplicateName: string | null;
}

export function RuidaControllerFilesPanel({
  disabled = false,
  refreshSignal = 0,
  onJobStarted,
}: RuidaControllerFilesPanelProps) {
  const { t } = useTranslation();
  const [files, setFiles] = useState<RuidaStoredFileInfo[]>([]);
  const [directoryId, setDirectoryId] = useState('');
  const [maxFiles, setMaxFiles] = useState<number>(RUIDA_MAX_CONTROLLER_FILES);
  const [selectedIndices, setSelectedIndices] = useState<number[]>([]);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmation, setConfirmation] = useState<PendingConfirmation | null>(null);
  const [pendingUpload, setPendingUpload] = useState<PendingRdUpload | null>(null);

  const directoryRevision = useRef(0);
  const refreshFiles = useCallback(async () => {
    const revision = ++directoryRevision.current;
    setDirectoryId('');
    setConfirmation(null);
    setSelectedIndices([]);
    setFiles([]);
    setLoading(true);
    setError(null);
    try {
      const result = await machineService.ruidaListFiles();
      if (revision !== directoryRevision.current) return;
      setDirectoryId(result.directory_id);
      setFiles(result.files);
      setMaxFiles(result.max_files || RUIDA_MAX_CONTROLLER_FILES);
    } catch (err) {
      if (revision === directoryRevision.current) setError(wrapBackendError(String(err)));
    } finally {
      if (revision === directoryRevision.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!disabled) {
      void refreshFiles();
    } else {
      directoryRevision.current++;
      setSelectedIndices([]);
      setConfirmation(null);
      setPendingUpload(null);
      setDirectoryId('');
      setFiles([]);
      setLoading(false);
    }
  }, [disabled, refreshSignal, refreshFiles]);

  const controlsLocked = disabled || loading || busy;
  const storagePercent = Math.min(100, Math.round((files.length / Math.max(1, maxFiles)) * 100));
  const nearCapacity = files.length >= RUIDA_STORAGE_WARNING_THRESHOLD;

  const selectedSingleFile =
    selectedIndices.length === 1
      ? files.find((file) => file.index === selectedIndices[0]) ?? null
      : null;

  const toggleIndex = (index: number) => {
    setConfirmation(null);
    setSelectedIndices((current) =>
      current.includes(index) ? current.filter((item) => item !== index) : [...current, index],
    );
  };

  const handleConfirmRun = async (file: RuidaStoredFileInfo) => {
    setBusy(true);
    setError(null);
    try {
      const progress = await machineService.ruidaRunFile(file.index, directoryId);
      setConfirmation(null);
      useNotificationStore
        .getState()
        .push(t('panels.machine.ruida_files.started_notification', { name: file.name }), 'info');
      onJobStarted(progress);
    } catch (err) {
      await refreshFiles();
      setError(wrapBackendError(String(err)));
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmDelete = async (indices: number[]) => {
    setBusy(true);
    setError(null);
    try {
      const revision = ++directoryRevision.current;
      const result = await machineService.ruidaDeleteFiles(indices, directoryId);
      if (revision !== directoryRevision.current) return;
      setDirectoryId(result.directory_id);
      setFiles(result.files);
      setMaxFiles(result.max_files || RUIDA_MAX_CONTROLLER_FILES);
      setSelectedIndices([]);
      setConfirmation(null);
      useNotificationStore.getState().push(
        t('panels.machine.ruida_files.deleted_notification', {
          count: result.deleted_indices.length,
        }),
        'info',
      );
    } catch (err) {
      await refreshFiles();
      setError(wrapBackendError(String(err)));
    } finally {
      setBusy(false);
    }
  };

  const handlePickRdUpload = async () => {
    setConfirmation(null);
    setError(null);
    try {
      const path = await machineService.pickRuidaRdFilePath();
      if (!path) return;
      setPendingUpload({
        path,
        name: sanitizeRuidaFilename(path, 'RDJOB'),
        overwrite: false,
        duplicateName: null,
      });
    } catch (err) {
      setError(wrapBackendError(String(err)));
    }
  };

  const handleConfirmRdUpload = async () => {
    if (!pendingUpload || busy) return;
    const { valid, normalized } = validateRuidaFilename(pendingUpload.name);
    if (!valid) return;
    setBusy(true);
    setError(null);
    try {
      const result = await machineService.ruidaUploadRdFile(
        pendingUpload.path,
        normalized,
        pendingUpload.overwrite,
      );
      setPendingUpload(null);
      useNotificationStore
        .getState()
        .push(
          t('panels.machine.ruida_files.uploaded_notification', { name: result.file.name }),
          'success',
        );
      await refreshFiles();
    } catch (err) {
      if (isRuidaDuplicateFileError(err) && !pendingUpload.overwrite) {
        setPendingUpload((current) =>
          current ? { ...current, duplicateName: normalized } : current,
        );
      } else {
        setError(wrapBackendError(String(err)));
      }
    } finally {
      setBusy(false);
    }
  };

  const uploadValidation = pendingUpload ? validateRuidaFilename(pendingUpload.name) : null;

  return (
    <Section title={t('panels.machine.ruida_files.title')}>
      <div className="flex flex-col gap-2" data-testid="ruida-controller-files-panel">
        {/* Storage capacity meter (N / 99) */}
        <div className="flex flex-col gap-1">
          <div className="flex items-center justify-between gap-2 text-hint">
            <span className="inline-flex items-center gap-1.5 font-medium text-bb-text-muted">
              <HardDrive size={14} aria-hidden />
              {t('panels.machine.ruida_files.title')}
            </span>
            <span
              data-testid="ruida-storage-count"
              className={`tabular-nums font-medium ${nearCapacity ? 'text-bb-warning-fg' : 'text-bb-text-soft'}`}
            >
              {t('panels.machine.ruida_files.storage_usage', {
                count: files.length,
                max: maxFiles,
              })}
            </span>
          </div>
          <div
            data-testid="ruida-storage-bar"
            role="progressbar"
            aria-valuenow={files.length}
            aria-valuemin={0}
            aria-valuemax={maxFiles}
            className="h-1.5 w-full overflow-hidden rounded-full bg-bb-track"
          >
            <div
              data-testid="ruida-storage-bar-fill"
              className={`h-full transition-all ${nearCapacity ? 'bg-bb-warning-fg' : 'bg-bb-accent'}`}
              style={{ width: `${storagePercent}%` }}
            />
          </div>
        </div>

        {/* Amber warning at >= 80 files */}
        {nearCapacity && (
          <MachineStateBanner
            tone="paused"
            testId="ruida-storage-warning"
            icon={<TriangleAlert size={16} />}
            title={t('panels.machine.ruida_files.storage_warning_title', {
              count: files.length,
              max: maxFiles,
            })}
          >
            {t('panels.machine.ruida_files.storage_warning_body')}
          </MachineStateBanner>
        )}

        {/* Toolbar: Refresh & Upload .rd */}
        <div className="flex flex-wrap gap-1.5">
          <Button
            data-testid="ruida-files-refresh"
            fill
            icon={<RefreshCw size={14} aria-hidden />}
            disabled={controlsLocked}
            onClick={() => void refreshFiles()}
          >
            {t('panels.machine.ruida_files.refresh')}
          </Button>
          <Button
            data-testid="ruida-files-upload-rd"
            fill
            icon={<Upload size={14} aria-hidden />}
            disabled={controlsLocked}
            onClick={() => void handlePickRdUpload()}
          >
            {t('panels.machine.ruida_files.upload_rd')}
          </Button>
        </div>

        {/* Inline .rd upload naming & overwrite form */}
        {pendingUpload && (
          <div
            data-testid="ruida-upload-rd-form"
            className="flex flex-col gap-2 rounded-bb-control border border-bb-border bg-bb-track p-2.5"
          >
            <div className="font-medium text-bb-text">
              {t('panels.machine.ruida_files.upload_rd_title')}
            </div>
            <TextInput
              label={t('panels.machine.ruida_files.filename_label')}
              labelHidden
              inputWidthClassName="w-full min-w-0 font-mono"
              data-testid="ruida-upload-rd-name-input"
              value={pendingUpload.name}
              maxLength={MAX_RUIDA_FILENAME_LENGTH}
              disabled={busy}
              onChange={(name) =>
                setPendingUpload((current) =>
                  current
                    ? { ...current, name, duplicateName: null }
                    : current,
                )
              }
            />
            {uploadValidation && !uploadValidation.valid && (
              <span className="text-hint text-bb-error-fg">
                {t('panels.machine.ruida_files.filename_invalid')}
              </span>
            )}
            <Toggle
              testId="ruida-upload-rd-overwrite-toggle"
              label={t('panels.machine.ruida_files.overwrite_label')}
              checked={pendingUpload.overwrite}
              disabled={busy}
              onChange={(overwrite) =>
                setPendingUpload((current) =>
                  current
                    ? { ...current, overwrite, duplicateName: overwrite ? null : current.duplicateName }
                    : current,
                )
              }
            />
            {pendingUpload.duplicateName && (
              <MachineStateBanner
                tone="paused"
                testId="ruida-upload-rd-duplicate-warning"
                icon={<TriangleAlert size={16} />}
                title={t('panels.machine.ruida_files.duplicate_warning', {
                  name: pendingUpload.duplicateName,
                })}
              />
            )}
            <div className="flex flex-wrap justify-end gap-1.5">
              <Button disabled={busy} onClick={() => setPendingUpload(null)}>
                {t('common.cancel')}
              </Button>
              <Button
                data-testid="ruida-upload-rd-confirm"
                tone="primary"
                disabled={busy || !uploadValidation?.valid}
                onClick={() => void handleConfirmRdUpload()}
              >
                {busy
                  ? t('panels.machine.ruida_files.uploading')
                  : t('panels.machine.ruida_files.upload_rd_action')}
              </Button>
            </div>
          </div>
        )}

        {/* File list */}
        <div
          data-testid="ruida-files-list"
          className="max-h-44 overflow-y-auto rounded-bb-control border border-bb-border bg-bb-surface"
        >
          {loading && files.length === 0 ? (
            <div className="px-2.5 py-3 text-center text-hint text-bb-text-muted">
              {t('panels.machine.ruida_files.loading')}
            </div>
          ) : files.length === 0 ? (
            <div className="px-2.5 py-3 text-center text-hint text-bb-text-muted">
              {t('panels.machine.ruida_files.empty')}
            </div>
          ) : (
            <ul className="m-0 list-none divide-y divide-bb-border p-0">
              {files.map((file) => {
                const selected = selectedIndices.includes(file.index);
                return (
                  <li key={`${file.index}-${file.name}`}>
                    <label
                      data-testid={`ruida-file-row-${file.index}`}
                      className={`flex cursor-pointer items-center gap-2 px-2.5 py-1.5 text-label ${
                        selected ? 'bg-bb-accent/15 text-bb-text' : 'hover:bg-bb-track'
                      }`}
                    >
                      <input type="checkbox"
                        checked={selected}
                        disabled={controlsLocked}
                        onChange={() => toggleIndex(file.index)}
                        aria-label={file.name}
                      />
                      <span className="w-6 shrink-0 text-right text-hint text-bb-text-muted tabular-nums">
                        #{file.index}
                      </span>
                      <span className="min-w-0 flex-1 truncate font-mono font-medium">
                        {file.name}
                      </span>
                    </label>
                  </li>
                );
              })}
            </ul>
          )}
        </div>

        {/* Inline confirmation banner for Run / Delete / Clear All */}
        {confirmation && (
          <div
            data-testid="ruida-files-confirmation"
            className="flex flex-col gap-2 rounded-bb-control border border-bb-border bg-bb-track p-2.5"
          >
            <MachineStateBanner
              tone={confirmation.kind === 'run' ? 'paused' : 'alarm'}
              icon={<TriangleAlert size={16} />}
              title={
                confirmation.kind === 'run'
                  ? t('panels.machine.ruida_files.confirm_run_title', {
                      name: confirmation.file.name,
                    })
                  : confirmation.kind === 'clear_all'
                    ? t('panels.machine.ruida_files.confirm_clear_title', {
                        count: confirmation.indices.length,
                      })
                    : t('panels.machine.ruida_files.confirm_delete_title', {
                        count: confirmation.indices.length,
                      })
              }
            >
              {confirmation.kind === 'run'
                ? t('panels.machine.ruida_files.confirm_run_body')
                : confirmation.kind === 'clear_all'
                  ? t('panels.machine.ruida_files.confirm_clear_body')
                  : t('panels.machine.ruida_files.confirm_delete_body')}
            </MachineStateBanner>
            <div className="flex flex-wrap justify-end gap-1.5">
              <Button disabled={busy} onClick={() => setConfirmation(null)}>
                {t('common.cancel')}
              </Button>
              {confirmation.kind === 'run' ? (
                <Button
                  data-testid="ruida-files-confirm-run"
                  tone="primary"
                  disabled={busy}
                  icon={<Play size={14} weight="fill" aria-hidden />}
                  onClick={() => void handleConfirmRun(confirmation.file)}
                >
                  {t('panels.machine.ruida_files.confirm_run_action')}
                </Button>
              ) : (
                <Button
                  data-testid="ruida-files-confirm-delete"
                  tone="danger"
                  disabled={busy}
                  icon={<Trash2 size={14} aria-hidden />}
                  onClick={() => void handleConfirmDelete(confirmation.indices)}
                >
                  {t('panels.machine.ruida_files.confirm_delete_action')}
                </Button>
              )}
            </div>
          </div>
        )}

        {/* Row actions: Run Selected, Delete Selected, Clear All */}
        <div className="flex flex-wrap gap-1.5">
          <Button
            data-testid="ruida-files-run"
            tone="primary"
            fill
            icon={<Play size={14} weight="fill" aria-hidden />}
            disabled={controlsLocked || !selectedSingleFile}
            onClick={() => {
              if (selectedSingleFile) {
                setConfirmation({ kind: CONFIRM_KIND_RUN, file: selectedSingleFile });
              }
            }}
          >
            {t('panels.machine.ruida_files.run_selected')}
          </Button>
          <Button
            data-testid="ruida-files-delete-selected"
            tone="danger"
            fill
            icon={<Trash2 size={14} aria-hidden />}
            disabled={controlsLocked || selectedIndices.length === 0}
            onClick={() =>
              setConfirmation({ kind: CONFIRM_KIND_DELETE_SELECTED, indices: [...selectedIndices] })
            }
          >
            {t('panels.machine.ruida_files.delete_selected')}
          </Button>
          <Button
            data-testid="ruida-files-clear-all"
            tone="danger"
            fill
            disabled={controlsLocked || files.length === 0}
            onClick={() =>
              setConfirmation({
                kind: CONFIRM_KIND_CLEAR_ALL,
                indices: files.map((file) => file.index),
              })
            }
          >
            {t('panels.machine.ruida_files.clear_all')}
          </Button>
        </div>

        {error && (
          <MachineStateBanner
            tone="alarm"
            testId="ruida-files-error"
            icon={<TriangleAlert size={16} />}
            title={error}
          />
        )}
      </div>
    </Section>
  );
}
