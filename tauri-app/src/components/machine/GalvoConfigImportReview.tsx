import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import type { GalvoConfigImportReport, GalvoSourceKind } from '../../types/machine';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';

interface GalvoConfigImportReviewProps {
  report: GalvoConfigImportReport;
  applying: boolean;
  error: string | null;
  onCancel: () => void;
  onConfirm: () => void;
}

function sourceLabel(kind: GalvoSourceKind, t: (key: string) => string): string {
  switch (kind) {
    case 'fiber':
      return t('controller_choice.galvo_source_fiber');
    case 'co2':
      return t('controller_choice.galvo_source_co2');
    case 'uv':
      return t('controller_choice.galvo_source_uv');
  }
}

export function GalvoConfigImportReview({
  report,
  applying,
  error,
  onCancel,
  onConfirm,
}: GalvoConfigImportReviewProps) {
  const { t, i18n } = useTranslation();
  const displayUnit = useAppStore((state) => state.settings?.display_unit ?? 'mm');
  const number = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 3 });
  const unit = lengthUnitLabel(displayUnit);
  const length = (mm: number) =>
    number.format(roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit));

  const { config } = report;
  const formatLabel =
    report.format === 'seacad_bslcfg'
      ? t('dialog.galvo_config_import.format_seacad')
      : t('dialog.galvo_config_import.format_ezcad');

  const rows: { key: string; label: string; value: string }[] = [
    {
      key: 'field_size',
      label: t('dialog.galvo_config_import.field_size'),
      value: `${length(config.field_width_mm)} x ${length(config.field_height_mm)} ${unit}`,
    },
  ];

  if (config.source_kind != null) {
    rows.push({
      key: 'source_kind',
      label: t('dialog.galvo_config_import.source_kind'),
      value: sourceLabel(config.source_kind, t),
    });
  }

  if (config.mopa_pulse_width_capable != null) {
    rows.push({
      key: 'mopa',
      label: t('dialog.galvo_config_import.mopa_capability'),
      value: config.mopa_pulse_width_capable
        ? t('dialog.galvo_config_import.value_enabled')
        : t('dialog.galvo_config_import.value_disabled'),
    });
  }

  if (config.frequency_khz_min != null || config.frequency_khz_max != null) {
    const min = config.frequency_khz_min != null ? number.format(config.frequency_khz_min) : '—';
    const max = config.frequency_khz_max != null ? number.format(config.frequency_khz_max) : '—';
    rows.push({
      key: 'frequency',
      label: t('dialog.galvo_config_import.frequency_range'),
      value: `${min} – ${max} kHz`,
    });
  }

  if (config.default_frequency_khz != null) {
    rows.push({
      key: 'default_frequency',
      label: t('dialog.galvo_config_import.default_frequency'),
      value: `${number.format(config.default_frequency_khz)} kHz`,
    });
  }

  if (config.swap_xy != null) {
    rows.push({
      key: 'swap_xy',
      label: t('controller_choice.galvo_swap_xy'),
      value: config.swap_xy
        ? t('dialog.galvo_config_import.value_yes')
        : t('dialog.galvo_config_import.value_no'),
    });
  }

  if (config.flip_x != null) {
    rows.push({
      key: 'flip_x',
      label: t('controller_choice.galvo_flip_x'),
      value: config.flip_x
        ? t('dialog.galvo_config_import.value_yes')
        : t('dialog.galvo_config_import.value_no'),
    });
  }

  if (config.flip_y != null) {
    rows.push({
      key: 'flip_y',
      label: t('controller_choice.galvo_flip_y'),
      value: config.flip_y
        ? t('dialog.galvo_config_import.value_yes')
        : t('dialog.galvo_config_import.value_no'),
    });
  }

  if (config.timing.jump_speed_mm_min != null) {
    rows.push({
      key: 'jump_speed',
      label: t('dialog.galvo_config_import.jump_speed'),
      value: `${number.format(config.timing.jump_speed_mm_min / 60)} mm/s`,
    });
  }

  if (config.timing.jump_delay_short_us != null) {
    rows.push({
      key: 'jump_delay_short',
      label: t('dialog.galvo_config_import.jump_delay_short'),
      value: `${number.format(config.timing.jump_delay_short_us)} µs`,
    });
  }

  if (config.timing.jump_delay_long_us != null) {
    rows.push({
      key: 'jump_delay_long',
      label: t('dialog.galvo_config_import.jump_delay_long'),
      value: `${number.format(config.timing.jump_delay_long_us)} µs`,
    });
  }

  if (config.timing.jump_delay_long_distance_mm != null) {
    rows.push({
      key: 'jump_delay_distance',
      label: t('dialog.galvo_config_import.jump_delay_distance'),
      value: `${length(config.timing.jump_delay_long_distance_mm)} ${unit}`,
    });
  }

  if (config.timing.laser_on_delay_us != null) {
    rows.push({
      key: 'laser_on_delay',
      label: t('dialog.galvo_config_import.laser_on_delay'),
      value: `${number.format(config.timing.laser_on_delay_us)} µs`,
    });
  }

  if (config.timing.laser_off_delay_us != null) {
    rows.push({
      key: 'laser_off_delay',
      label: t('dialog.galvo_config_import.laser_off_delay'),
      value: `${number.format(config.timing.laser_off_delay_us)} µs`,
    });
  }

  if (config.timing.mark_end_delay_us != null) {
    rows.push({
      key: 'mark_end_delay',
      label: t('dialog.galvo_config_import.mark_end_delay'),
      value: `${number.format(config.timing.mark_end_delay_us)} µs`,
    });
  }

  if (config.timing.polygon_delay_us != null) {
    rows.push({
      key: 'polygon_delay',
      label: t('dialog.galvo_config_import.polygon_delay'),
      value: `${number.format(config.timing.polygon_delay_us)} µs`,
    });
  }

  if (config.pointer_offset_x_mm != null || config.pointer_offset_y_mm != null) {
    const ox = config.pointer_offset_x_mm ?? 0;
    const oy = config.pointer_offset_y_mm ?? 0;
    rows.push({
      key: 'pointer_offset',
      label: t('dialog.galvo_config_import.red_dot_offset'),
      value: `${length(ox)}, ${length(oy)} ${unit}`,
    });
  }

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{ state: { applying, rows, warnings: report.warnings }, apply: applying ? undefined : onConfirm }}
      title={t('dialog.galvo_config_import.review_title')}
      titleId="galvo-config-import-review-title"
      testId="galvo-config-import-review"
      initialWidth={560}
      initialHeight={560}
      minWidth={380}
      minHeight={320}
      onRequestClose={applying ? undefined : onCancel}
      closeOnBackdropClick
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.quiet} disabled={applying} onClick={onCancel}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.primary}
            disabled={applying}
            onClick={onConfirm}
            data-testid="galvo-config-import-confirm"
          >
            {t('dialog.galvo_config_import.apply_button')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div
        className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 text-label text-bb-text"
        aria-busy={applying}
      >
        <div className="flex flex-wrap items-center gap-2">
          <span className="rounded-bb-control bg-bb-accent/[0.14] px-2 py-0.5 text-hint font-medium text-bb-accent">
            {formatLabel}
          </span>
          <span className="break-all font-mono text-hint text-bb-text-muted" data-testid="galvo-config-import-filename">
            {report.file_name}
          </span>
        </div>

        <p className="m-0 text-hint text-bb-text-muted">
          {t('dialog.galvo_config_import.review_summary')}
        </p>

        <dl
          className="grid grid-cols-[minmax(10rem,auto)_1fr] gap-x-4 gap-y-1.5 rounded-bb-control border border-bb-border bg-bb-surface p-3"
          data-testid="galvo-config-import-values"
        >
          {rows.map((row) => (
            <div key={row.key} className="contents">
              <dt className="text-bb-text-muted">{row.label}</dt>
              <dd className="m-0 font-medium tabular-nums">{row.value}</dd>
            </div>
          ))}
        </dl>

        {config.referenced_cor_file && (
          <DialogNotice tone={DIALOG_TONE.info} testId="galvo-config-import-cor-notice">
            <p className="m-0 font-medium">
              {t('dialog.galvo_config_import.cor_file_heading', {
                file: config.referenced_cor_file,
              })}
            </p>
            <p className="mt-1 m-0 text-hint text-bb-text-soft">
              {t('dialog.galvo_config_import.cor_file_hint')}
            </p>
          </DialogNotice>
        )}

        {report.warnings.length > 0 && (
          <DialogNotice tone={DIALOG_TONE.warning} testId="galvo-config-import-warnings">
            <ul className="m-0 list-disc space-y-1 pl-4">
              {report.warnings.map((warning, index) => (
                <li key={index} className="break-words">{warning}</li>
              ))}
            </ul>
          </DialogNotice>
        )}

        {error && (
          <DialogNotice tone={DIALOG_TONE.error} role="alert" testId="galvo-config-import-error">
            {error}
          </DialogNotice>
        )}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
