import { useTranslation } from 'react-i18next';
import type { MachineProfile } from '../../types/machine';
import {
  defaultGcodeSource,
  formatGcodeSourceLabel,
  isMultiSourceGcodeProfile,
  resolveEntryGcodeSource,
} from '../../utils/gcodeSource';
import { Select } from '../shared/Select';
import type { SelectOption } from '../shared/Select';

interface GcodeSourceControlProps {
  profile: MachineProfile | null;
  sourceId?: string | null;
  onChange: (sourceId: string) => void;
}

/**
 * Per-sub-layer laser source picker for multi-source G-code machines.
 * Renders nothing unless the active machine profile defines more than one
 * G-code laser source.
 */
export function GcodeSourceControl({ profile, sourceId, onChange }: GcodeSourceControlProps) {
  const { t } = useTranslation();

  if (!isMultiSourceGcodeProfile(profile)) {
    return null;
  }

  const sources = profile?.gcode_sources ?? [];
  const defaultSource = defaultGcodeSource(profile);
  const resolved = resolveEntryGcodeSource(profile, sourceId);
  const value = sourceId ?? defaultSource?.id ?? '';

  const options: SelectOption[] = [
    ...(resolved.isUnknown && sourceId
      ? [
          {
            value: sourceId,
            label: t('panels.sub_layer_stack.gcode_source_unknown', { id: sourceId }),
          },
        ]
      : []),
    ...sources.map((source) => ({
      value: source.id,
      label: formatGcodeSourceLabel(source),
    })),
  ];

  return (
    <div className="flex flex-col gap-1" data-cut-control="advanced" data-testid="gcode-source-control">
      <Select
        wrapLabel
        testId="gcode-source-select"
        label={t('panels.sub_layer_stack.gcode_source')}
        value={value}
        options={options}
        onChange={onChange}
      />
      {resolved.isUnknown && sourceId && (
        <p role="alert" className="text-hint text-bb-error-fg" data-testid="gcode-source-unknown-warning">
          {t('panels.sub_layer_stack.gcode_source_unknown_warning', { id: sourceId })}
        </p>
      )}
      {resolved.source && !resolved.source.visible_for_framing && (
        <p className="text-hint text-bb-text-muted" data-testid="gcode-source-ir-hint">
          {t('panels.sub_layer_stack.gcode_source_ir_hint')}
        </p>
      )}
    </div>
  );
}
