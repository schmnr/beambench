import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Send, TriangleAlert } from '../../icons';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter, dialogControlClassName } from '../shared/DialogPrimitives';
import { Toggle } from '../shared/Toggle';
import { MachineStateBanner } from './MachineStateBanner';
import { machineService } from '../../services/machineService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import {
  MAX_RUIDA_FILENAME_LENGTH,
  isRuidaDuplicateFileError,
  sanitizeRuidaFilename,
  validateRuidaFilename,
} from '../../utils/ruidaFilename';
import type { RuidaSendJobResult } from '../../types/machine';
import type { SessionJobOptions } from '../../types/jobOptions';

interface RuidaSendJobDialogProps {
  defaultProjectName?: string | null;
  jobOptions?: SessionJobOptions;
  onClose: () => void;
  onSent: (result: RuidaSendJobResult) => void;
}

export function RuidaSendJobDialog({
  defaultProjectName,
  jobOptions,
  onClose,
  onSent,
}: RuidaSendJobDialogProps) {
  const { t } = useTranslation();
  const [filename, setFilename] = useState(() =>
    sanitizeRuidaFilename(defaultProjectName ?? 'JOB'),
  );
  const [overwrite, setOverwrite] = useState(false);
  const [busy, setBusy] = useState(false);
  const [duplicateName, setDuplicateName] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const { valid, normalized } = validateRuidaFilename(filename);

  useEffect(() => {
    setDuplicateName(null);
    setErrorMessage(null);
  }, [filename]);

  const handleSubmit = async () => {
    if (!valid || busy) return;
    setBusy(true);
    setErrorMessage(null);
    setDuplicateName(null);
    try {
      const result = await machineService.ruidaSendJob(normalized, overwrite, jobOptions);
      useNotificationStore
        .getState()
        .push(
          t('panels.machine.ruida_files.sent_notification', { name: result.file.name }),
          'success',
        );
      onSent(result);
      onClose();
    } catch (error) {
      if (isRuidaDuplicateFileError(error) && !overwrite) {
        setDuplicateName(normalized);
      } else {
        setErrorMessage(wrapBackendError(String(error)));
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <MovableResizableDialogFrame
      title={t('panels.machine.ruida_files.send_dialog_title')}
      titleId="ruida-send-job-dialog-title"
      testId="ruida-send-job-dialog"
      initialWidth={430}
      initialHeight={320}
      minWidth={360}
      minHeight={280}
      onRequestClose={busy ? () => {} : onClose}
      closeOnBackdropClick={!busy}
      footer={
        <DialogFooter>
          <DialogButton disabled={busy} onClick={onClose}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            data-testid="ruida-send-confirm-button"
            tone="primary"
            disabled={!valid || busy}
            onClick={() => void handleSubmit()}
          >
            <span className="inline-flex items-center gap-1.5">
              <Send size={14} aria-hidden />
              {busy
                ? t('panels.machine.ruida_files.sending')
                : t('panels.machine.ruida_files.send_action')}
            </span>
          </DialogButton>
        </DialogFooter>
      }
    >
      <form
        className="flex flex-1 flex-col gap-3 p-3.5 text-label"
        onSubmit={(event) => {
          event.preventDefault();
          void handleSubmit();
        }}
      >
        <p className="m-0 text-bb-text-soft">
          {t('panels.machine.ruida_files.send_dialog_description')}
        </p>

        <label className="flex flex-col gap-1">
          <span className="font-medium text-bb-text">
            {t('panels.machine.ruida_files.filename_label')}
          </span>
          <input
            data-testid="ruida-send-filename-input"
            type="text"
            value={filename}
            maxLength={MAX_RUIDA_FILENAME_LENGTH}
            disabled={busy}
            autoFocus
            onChange={(event) => setFilename(event.target.value)}
            className={`${dialogControlClassName} font-mono uppercase`}
          />
          <span
            className={`text-hint ${valid ? 'text-bb-text-muted' : 'text-bb-error-fg'}`}
            data-testid="ruida-send-filename-hint"
          >
            {valid
              ? t('panels.machine.ruida_files.filename_hint')
              : t('panels.machine.ruida_files.filename_invalid')}
          </span>
        </label>

        <Toggle
          testId="ruida-send-overwrite-toggle"
          label={t('panels.machine.ruida_files.overwrite_label')}
          checked={overwrite}
          disabled={busy}
          onChange={(checked) => {
            setOverwrite(checked);
            if (checked) setDuplicateName(null);
          }}
        />

        {duplicateName && (
          <MachineStateBanner
            tone="paused"
            testId="ruida-send-duplicate-warning"
            icon={<TriangleAlert size={16} />}
            title={t('panels.machine.ruida_files.duplicate_warning', { name: duplicateName })}
          />
        )}

        {errorMessage && (
          <MachineStateBanner
            tone="alarm"
            testId="ruida-send-error"
            icon={<TriangleAlert size={16} />}
            title={errorMessage}
          />
        )}
      </form>
    </MovableResizableDialogFrame>
  );
}
