import { useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import type {
  DeviceFileImportReport,
  ImportedControllerSupport,
  MachineProfile,
} from '../../types/machine';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';

interface DeviceFileImportReviewProps {
  report: DeviceFileImportReport;
  importing: boolean;
  error: string | null;
  onCancel: () => void;
  onImport: (profiles: MachineProfile[]) => void;
}

function statusBadgeClass(status: ImportedControllerSupport): string {
  switch (status) {
    case 'supported':
      return 'bg-bb-accent/[0.14] text-bb-accent';
    case 'experimental':
      return 'bg-bb-warning-bg text-bb-warning-fg';
    case 'unsupported':
      return 'bg-bb-error-bg text-bb-error-fg';
  }
}

export function DeviceFileImportReview({
  report,
  importing,
  error,
  onCancel,
  onImport,
}: DeviceFileImportReviewProps) {
  const { t } = useTranslation();

  const [selectedIndices, setSelectedIndices] = useState<Set<number>>(() => {
    const initial = new Set<number>();
    report.devices.forEach((device, index) => {
      if (device.importable && device.profile) {
        initial.add(index);
      }
    });
    return initial;
  });

  const importableCount = useMemo(
    () => report.devices.filter((d) => d.importable && d.profile).length,
    [report.devices],
  );
  const unsupportedCount = report.devices.length - importableCount;

  const selectedProfiles = useMemo(
    () =>
      report.devices
        .map((device, index) => (selectedIndices.has(index) && device.importable ? device.profile : null))
        .filter((profile): profile is MachineProfile => profile != null),
    [report.devices, selectedIndices],
  );

  const toggleIndex = (index: number) => {
    setSelectedIndices((current) => {
      const next = new Set(current);
      if (next.has(index)) {
        next.delete(index);
      } else {
        next.add(index);
      }
      return next;
    });
  };

  const statusLabel = (status: ImportedControllerSupport) => {
    switch (status) {
      case 'supported':
        return t('dialog.machine_profile.device_file_status_supported');
      case 'experimental':
        return t('dialog.machine_profile.device_file_status_experimental');
      case 'unsupported':
        return t('dialog.machine_profile.device_file_status_unsupported');
    }
  };

  const controls = {
    state: {
      importing, devices: report.devices.map((d, i) => ({
        name: d.display_name, supported: d.support_status, selected: selectedIndices.has(i), warnings: d.warnings,
      })),
    },
    actions: Object.fromEntries(report.devices.flatMap((d, i) =>
      !importing && d.importable && d.profile ? [['toggle_' + i, () => toggleIndex(i)]] : [])),
    apply: !importing && selectedProfiles.length ? () => onImport(selectedProfiles) : undefined,
  };
  return createPortal(
    <MovableResizableDialogFrame
      agentControls={controls}
      title={t('dialog.machine_profile.device_file_review_title')}
      titleId="device-file-import-review-title"
      testId="device-file-import-review"
      initialWidth={660}
      initialHeight={640}
      minWidth={400}
      minHeight={340}
      onRequestClose={importing ? undefined : onCancel}
      closeOnBackdropClick
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.quiet} disabled={importing} onClick={onCancel}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.primary}
            disabled={importing || selectedProfiles.length === 0}
            onClick={() => onImport(selectedProfiles)}
            data-testid="device-file-import-confirm"
          >
            {t('menus.file.import')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div
        className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 text-label text-bb-text"
        aria-busy={importing}
      >
        <p className="m-0">
          {t('dialog.machine_profile.device_file_summary', {
            importable: importableCount,
            unsupported: unsupportedCount,
          })}
        </p>

        {report.vendor && (report.vendor.vendor_name || report.vendor.vendor_url || report.vendor.support_url) && (
          <DialogNotice tone={DIALOG_TONE.info} testId="device-file-vendor-info">
            <div className="space-y-0.5 break-words">
              {report.vendor.vendor_name && <p className="m-0 font-medium">{report.vendor.vendor_name}</p>}
              {report.vendor.vendor_url && <p className="m-0 text-hint text-bb-text-muted">{report.vendor.vendor_url}</p>}
              {report.vendor.support_url && <p className="m-0 text-hint text-bb-text-muted">{report.vendor.support_url}</p>}
            </div>
          </DialogNotice>
        )}

        <DialogNotice tone={DIALOG_TONE.warning}>
          {t('dialog.machine_profile.device_file_notice')}
        </DialogNotice>

        {report.warnings.length > 0 && (
          <DialogNotice tone={DIALOG_TONE.warning} testId="device-file-archive-warnings">
            <ul className="m-0 list-disc space-y-1 pl-4">
              {report.warnings.map((warning, index) => (
                <li key={index} className="break-words">{warning}</li>
              ))}
            </ul>
          </DialogNotice>
        )}

        {error && (
          <DialogNotice tone={DIALOG_TONE.error} role="alert">
            {error}
          </DialogNotice>
        )}

        <div className="space-y-2.5">
          {report.devices.map((device, index) => {
            const canSelect = device.importable && Boolean(device.profile);
            const checked = canSelect && selectedIndices.has(index);
            return (
              <div
                key={`${device.source_file}:${device.display_name}:${index}`}
                className="rounded-bb-control border border-bb-border p-3"
                data-testid={`device-file-review-item-${index}`}
              >
                <div className="flex items-start gap-2.5">
                  <input type="checkbox"
                    className="mt-0.5 shrink-0"
                    checked={checked}
                    disabled={!canSelect || importing}
                    aria-label={t('dialog.machine_profile.device_file_select_device', {
                      name: device.display_name,
                    })}
                    onChange={() => toggleIndex(index)}
                  />
                  <div className="min-w-0 flex-1 space-y-2">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="break-words font-medium">{device.display_name}</span>
                      <span
                        className={`rounded-bb-control px-1.5 py-0.5 text-hint font-medium ${statusBadgeClass(device.support_status)}`}
                      >
                        {statusLabel(device.support_status)}
                      </span>
                      <span className="text-hint text-bb-text-muted">
                        {device.firmware_type}
                      </span>
                      {device.source_file && (
                        <span className="text-hint text-bb-text-muted">
                          {device.source_file}
                        </span>
                      )}
                    </div>

                    <details open className="space-y-1.5">
                      <summary className="cursor-pointer text-hint font-medium text-bb-text-soft">
                        {t('dialog.machine_profile.device_file_mapped')} ({device.found.length})
                      </summary>
                      {device.found.length > 0 && (
                        <ul className="m-0 list-disc space-y-0.5 pl-4 text-hint text-bb-text-soft">
                          {device.found.map((item, foundIndex) => (
                            <li key={foundIndex} className="break-words">{item}</li>
                          ))}
                        </ul>
                      )}
                    </details>

                    {device.warnings.length > 0 && (
                      <DialogNotice
                        tone={device.importable ? DIALOG_TONE.warning : DIALOG_TONE.error}
                        testId={`device-file-review-warnings-${index}`}
                      >
                        <p className="m-0 mb-1 text-hint font-medium">
                          {t('dialog.machine_profile.device_file_warnings')}
                        </p>
                        <ul className="m-0 list-disc space-y-0.5 pl-4 text-hint">
                          {device.warnings.map((warning, warnIndex) => (
                            <li key={warnIndex} className="break-words">{warning}</li>
                          ))}
                        </ul>
                      </DialogNotice>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
