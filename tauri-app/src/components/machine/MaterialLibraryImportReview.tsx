import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import type { ClbImportReport } from '../../types/material';
import { useAppStore } from '../../stores/appStore';
import { formatSpeedForDisplay, speedUnitLabel } from '../../utils/speedUnits';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';

interface Props {
  report: ClbImportReport;
  importing: boolean;
  error: string | null;
  onCancel: () => void;
  onImport: () => void;
}

export function MaterialLibraryImportReview({ report, importing, error, onCancel, onImport }: Props) {
  const { t } = useTranslation();
  const settings = useAppStore((s) => s.settings);
  const unit = settings?.display_unit ?? 'mm';
  const timeUnit = useSpeedTimeUnit();

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        state: { importing, error, presets: report.presets, skipped: report.skipped },
        apply: !importing && report.presets.length ? onImport : undefined,
      }}
      title={t('panels.machine.material_library.clb_review')}
      titleId="clb-review-title"
      testId="clb-import-review"
      initialWidth={620}
      initialHeight={640}
      minWidth={360}
      minHeight={300}
      onRequestClose={importing ? undefined : onCancel}
      closeOnBackdropClick
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.quiet} disabled={importing} onClick={onCancel}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} disabled={importing || report.presets.length === 0} onClick={onImport}>
            {t('panels.machine.material_library.import')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 text-label text-bb-text" aria-busy={importing}>
        <p className="m-0">{t('panels.machine.material_library.clb_summary', { count: report.presets.length, skipped: report.skipped.length })}</p>
        <DialogNotice tone={DIALOG_TONE.warning}>
          {t('panels.machine.material_library.clb_notice')}
        </DialogNotice>
        {error && <DialogNotice tone={DIALOG_TONE.error} role="alert">{error}</DialogNotice>}
        {report.presets.map((preset) => (
          <details key={preset.id} className="border-b border-bb-border pb-2">
            <summary tabIndex={0} className="cursor-pointer break-words font-medium">
              {preset.name} ({(preset.entries?.length ?? 0) > 1
                ? t('panels.layer_settings.sub_layers_count', { count: preset.entries!.length })
                : t(`panels.machine.material_library.operation.${preset.operation}`)})
            </summary>
            {preset.entries?.length ? preset.entries.map((entry, index) => (
              <div key={index} className="my-3 text-label">
                <p className="m-0 font-medium">{index + 1}. {t(`panels.machine.material_library.operation.${entry.operation}`)}</p>
                <dl className="my-2 grid grid-cols-2 gap-x-4 gap-y-1 text-bb-text-soft">
                  <dt>{t('panels.machine.material_library.speed_with_unit', { unit: speedUnitLabel(unit, timeUnit) })}</dt>
                  <dd>{formatSpeedForDisplay(entry.speed_mm_min, unit, timeUnit)}</dd>
                  <dt>{t('panels.sub_layer_stack.power_percent')}</dt><dd>{entry.power_percent}</dd>
                  <dt>{t('panels.sub_layer_stack.min_power_percent')}</dt><dd>{entry.power_min_percent}</dd>
                  <dt>{t('panels.machine.material_library.passes')}</dt><dd>{entry.vector_settings?.passes ?? entry.raster_settings?.passes ?? 1}</dd>
                  <dt>{t('panels.sub_layer_stack.air_assist')}</dt><dd>{t(entry.air_assist ? 'common.on' : 'common.off')}</dd>
                  <dt>{t('panels.sub_layer_stack.z_offset_mm')}</dt><dd>{roundDisplayLength(mmToDisplay(entry.z_offset_mm, unit), unit)} {lengthUnitLabel(unit)}</dd>
                  {entry.vector_settings && <><dt>{t('panels.sub_layer_stack.kerf_offset_mm')}</dt><dd>{roundDisplayLength(mmToDisplay(entry.vector_settings.kerf_offset_mm ?? 0, unit), unit)} {lengthUnitLabel(unit)}</dd></>}
                  <dt>{t('panels.sub_layer_stack.output')}</dt><dd>{t(entry.output_enabled ? 'common.on' : 'common.off')}</dd>
                </dl>
              </div>
            )) : <dl className="my-2 grid grid-cols-2 gap-x-4 gap-y-1 text-label text-bb-text-soft">
              <dt>{t('panels.machine.material_library.speed_with_unit', { unit: speedUnitLabel(unit, timeUnit) })}</dt>
              <dd>{formatSpeedForDisplay(preset.speed_mm_min, unit, timeUnit)}</dd>
              <dt>{t('panels.machine.material_library.power_percent')}</dt><dd>{preset.power_percent}</dd>
              <dt>{t('panels.machine.material_library.passes')}</dt><dd>{preset.passes}</dd>
            </dl>}
            <pre className="m-0 whitespace-pre-wrap break-words text-hint text-bb-text-muted">{preset.notes}</pre>
          </details>
        ))}
        {report.skipped.length > 0 && (
          <DialogNotice tone={DIALOG_TONE.warning} testId="clb-import-skipped">
            {report.skipped.map((item, index) => (
              <p key={index} className="m-0 break-words">{item.name}: {item.reason}</p>
            ))}
          </DialogNotice>
        )}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
