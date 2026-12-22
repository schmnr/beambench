import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import type { MachineProfile } from '../../types/machine';
import type { Layer, ProjectObject } from '../../types/project';
import {
  activeProjectGcodeSources,
  formatGcodeSourceLabel,
  isMultiSourceGcodeProfile,
} from '../../utils/gcodeSource';
import { Toggle } from '../shared/Toggle';

interface GcodeSourceSummaryProps {
  profile: MachineProfile | null;
  layers: Layer[];
  objects?: ProjectObject[];
}

/**
 * Planned laser source summary for multi-source G-code profiles in LaserPanel.
 * Renders nothing on single-source machines.
 */
export function GcodeSourceSummary({ profile, layers, objects }: GcodeSourceSummaryProps) {
  const { t } = useTranslation();
  const summary = useMemo(
    () => activeProjectGcodeSources(profile, layers, objects),
    [profile, layers, objects],
  );

  if (!isMultiSourceGcodeProfile(profile)) {
    return null;
  }

  if (summary.sources.length === 0 && summary.unknownSourceIds.length === 0) {
    return null;
  }

  return (
    <div
      className="flex flex-col gap-1 rounded-bb-control bg-bb-track px-2.5 py-1.5 text-label"
      data-testid="gcode-source-summary"
    >
      {summary.sources.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-1">
          <span className="text-bb-text-muted">{t('panels.machine.laser.planned_source')}</span>
          <strong className="text-bb-text">
            {summary.sources.map(formatGcodeSourceLabel).join(' / ')}
          </strong>
        </div>
      )}
      {summary.unknownSourceIds.length > 0 && (
        <p role="alert" className="m-0 text-hint text-bb-error-fg" data-testid="gcode-source-summary-unknown">
          {t('panels.machine.laser.gcode_source_unknown_notice', {
            sources: summary.unknownSourceIds.join(', '),
          })}
        </p>
      )}
    </div>
  );
}

interface GcodeVisibleFrameNoticeProps {
  profile: MachineProfile | null;
  layers: Layer[];
  objects?: ProjectObject[];
  useVisibleSource: boolean;
  onUseVisibleSourceChange: (next: boolean) => void;
  disabled: boolean;
}

/**
 * Visible-source framing toggle and indicator for multi-source G-code profiles
 * that provide a visible framing source (e.g., 450 nm blue diode alongside 1064 nm IR).
 */
export function GcodeVisibleFrameNotice({
  profile,
  layers,
  objects,
  useVisibleSource,
  onUseVisibleSourceChange,
  disabled,
}: GcodeVisibleFrameNoticeProps) {
  const { t } = useTranslation();
  const summary = useMemo(
    () => activeProjectGcodeSources(profile, layers, objects),
    [profile, layers, objects],
  );

  if (!isMultiSourceGcodeProfile(profile) || !summary.visibleFramingSource) {
    return null;
  }

  const visibleName = formatGcodeSourceLabel(summary.visibleFramingSource);

  return (
    <div className="flex flex-col gap-1" data-testid="visible-source-frame-section">
      <Toggle
        label={t('panels.machine.laser.visible_source_framing_toggle', { source: visibleName })}
        testId="visible-source-frame-toggle"
        checked={useVisibleSource}
        disabled={disabled}
        onChange={onUseVisibleSourceChange}
      />
      {useVisibleSource && (
        <p
          role="status"
          data-testid="visible-source-frame-notice"
          className="m-0 rounded-bb-control bg-bb-track px-2.5 py-1.5 text-hint text-bb-text-soft"
        >
          {summary.hasInvisibleOnly
            ? t('panels.machine.laser.visible_source_framing_ir_notice', { source: visibleName })
            : t('panels.machine.laser.visible_source_framing_notice', { source: visibleName })}
        </p>
      )}
    </div>
  );
}
