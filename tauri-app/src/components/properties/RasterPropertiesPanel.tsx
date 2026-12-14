import { useTranslation } from 'react-i18next';
import { ImageDown, ScanLine, SlidersHorizontal } from '../../icons';
import { useProjectStore } from '../../stores/projectStore';
import { executeAppCommand } from '../../commands/appCommands';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import type { ObjectData } from '../../types/project';
import { INSPECTOR_SECTION_HEADER_CLASS } from '../shared/panelAppearance';
import { Button } from '../shared/Button';
import { Select } from '../shared/Select';
import { Tooltip } from '../shared/Tooltip';

interface RasterPropertiesPanelProps {
  objectId: string;
  data: Extract<ObjectData, { type: 'raster_image' }>;
}

type MaskPolarity = NonNullable<Extract<ObjectData, { type: 'raster_image' }>['masks']>[number]['polarity'];

const ACTION_ICON_CLASS = 'shrink-0 text-bb-accent';

export function RasterPropertiesPanel({ objectId, data }: RasterPropertiesPanelProps) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const setImageMaskPolarity = useProjectStore((s) => s.setImageMaskPolarity);
  const removeImageMask = useProjectStore((s) => s.removeImageMask);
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
      <div className="grid grid-cols-2 gap-1.5" role="group" aria-label={imageTitle}>
        <Button
          icon={<SlidersHorizontal size={16} className={ACTION_ICON_CLASS} />}
          onClick={() => void executeAppCommand(APP_COMMANDS.TOOLS_ADJUST_IMAGE)}
          wrap
        >
          {t('menus.tools.adjust_image')}
        </Button>
        <Button
          icon={<ScanLine size={16} className={ACTION_ICON_CLASS} />}
          onClick={() => void executeAppCommand(APP_COMMANDS.TOOLS_TRACE_IMAGE)}
          wrap
        >
          {t('menus.tools.trace_image')}
        </Button>
        <Button
          icon={<ImageDown size={16} className={ACTION_ICON_CLASS} />}
          className="col-span-2"
          onClick={() => void executeAppCommand(APP_COMMANDS.FILE_SAVE_PROCESSED_BITMAP)}
          wrap
        >
          {t('menus.file.export_processed_image')}
        </Button>
      </div>
      {masks.length > 0 && (
        <div className="rounded-bb-control border border-bb-border bg-bb-surface-2 px-2 py-1.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-label font-medium text-bb-text">{t('panels.raster_properties.masks_count', { count: masks.length })}</span>
            <Button tone="quiet" onClick={() => void removeImageMask(objectId)}>
              {t('panels.raster_properties.clear')}
            </Button>
          </div>
          <div className="mt-1 flex flex-col gap-1">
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
                      // Like a native select, picking the shown polarity again changes nothing.
                      if (value === mask.polarity) return;
                      void setImageMaskPolarity(objectId, mask.object_id, value as MaskPolarity);
                    }}
                  />
                  <Tooltip label={removeMaskTitle}>
                    <Button
                      tone="quiet"
                      aria-label={removeMaskTitle}
                      onClick={() => void removeImageMask(objectId, mask.object_id)}
                    >
                      {t('panels.raster_properties.remove')}
                    </Button>
                  </Tooltip>
                </div>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
