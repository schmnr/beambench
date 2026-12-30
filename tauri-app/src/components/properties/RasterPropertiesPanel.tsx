import { RangeInput } from '../shared/RangeInput';
import { useUiStore } from '../../stores/uiStore';
import { ToolButton } from '../shared/ToolButton';
import { useTranslation } from 'react-i18next';
import { Trash2, X, ImageDown, ScanLine, SlidersHorizontal } from '../../icons';
import { useProjectStore } from '../../stores/projectStore';
import { executeAppCommand } from '../../commands/appCommands';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import type { ObjectData } from '../../types/project';
import { INSPECTOR_SECTION_HEADER_CLASS } from '../shared/panelAppearance';
import { Select } from '../shared/Select';

interface RasterPropertiesPanelProps {
  objectId: string;
  data: Extract<ObjectData, { type: 'raster_image' }>;
}

type MaskPolarity = NonNullable<Extract<ObjectData, { type: 'raster_image' }>['masks']>[number]['polarity'];

export function RasterPropertiesPanel({ objectId, data }: RasterPropertiesPanelProps) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const setImageMaskPolarity = useProjectStore((s) => s.setImageMaskPolarity);
  const removeImageMask = useProjectStore((s) => s.removeImageMask);
  const maskVisibility = useUiStore(s => s.maskVisibility);
  const masks = data.masks ?? [];
  const imageTitle = t('panels.layers.mode.image');
  const removeMaskTitle = t('panels.raster_properties.remove_mask_title');
  const polarityOptions = [
    { value: 'keep_inside', label: t('panels.raster_properties.keep_inside') },
    { value: 'keep_outside', label: t('panels.raster_properties.keep_outside') },
  ];

  return (
    <div className="flex flex-col gap-1.5 pt-1 border-t border-bb-border">
      <div className={INSPECTOR_SECTION_HEADER_CLASS}>{imageTitle}</div>
      <div className="flex flex-wrap items-center justify-center gap-1.5" role="group" aria-label={imageTitle}>
        <ToolButton label={t('menus.tools.adjust_image')} icon={<SlidersHorizontal size={16} aria-hidden />}
          commandId={APP_COMMANDS.TOOLS_ADJUST_IMAGE} onClick={() => void executeAppCommand(APP_COMMANDS.TOOLS_ADJUST_IMAGE)} />
        <ToolButton label={t('menus.tools.trace_image')} icon={<ScanLine size={16} aria-hidden />}
          commandId={APP_COMMANDS.TOOLS_TRACE_IMAGE} onClick={() => void executeAppCommand(APP_COMMANDS.TOOLS_TRACE_IMAGE)} />
        <ToolButton label={t('menus.file.export_processed_image')} icon={<ImageDown size={16} aria-hidden />}
          commandId={APP_COMMANDS.FILE_SAVE_PROCESSED_BITMAP} onClick={() => void executeAppCommand(APP_COMMANDS.FILE_SAVE_PROCESSED_BITMAP)} />
      </div>
      {masks.length > 0 && (
        <div className="rounded-bb-control border border-bb-border bg-bb-surface-2 px-2 py-1.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-label font-medium text-bb-text">{t('panels.raster_properties.masks_count', { count: masks.length })}</span>
            <ToolButton label={t('panels.raster_properties.clear')} icon={<Trash2 size={16} aria-hidden />}
              tone="quiet" onClick={() => void removeImageMask(objectId)} />
          </div>
          <div className="mt-1 flex flex-col gap-1">
            <RangeInput label={t('workshop.mask_opacity') + ' (%)'} value={maskVisibility}
              min={0} max={100} step={1} onChange={value => useUiStore.setState({ maskVisibility: value })} />
            <p className="text-hint text-bb-text-muted">{t('workshop.mask_note')}</p>
            {masks.map((mask) => {
              const maskObject = project?.objects.find((o) => o.id === mask.object_id);
              const maskName = maskObject?.name ?? t('panels.raster_properties.missing_mask');
              return (
                <div key={mask.object_id} className="flex items-center gap-1 text-label">
                  {/* The mask's name is the select's visible label (it had no name before). */}
                  <Select
                    label={maskName}
                    truncateLabel
                    value={mask.polarity}
                    options={polarityOptions}
                    onChange={(value) => {
                      void setImageMaskPolarity(objectId, mask.object_id, value as MaskPolarity);
                    }}
                  />
                  <ToolButton tone="quiet" label={removeMaskTitle} icon={<X size={16} aria-hidden />}
                    onClick={() => void removeImageMask(objectId, mask.object_id)} />
                </div>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
