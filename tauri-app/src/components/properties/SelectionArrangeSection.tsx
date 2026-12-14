import { useTranslation } from 'react-i18next';
import {
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignEndHorizontal,
  AlignEndVertical,
  AlignHorizontalSpaceAround,
  AlignStartHorizontal,
  AlignStartVertical,
  AlignVerticalSpaceAround,
  Group,
  Ungroup,
} from '../../icons';
import type { AlignmentType, DistributionDirection } from '../../types/project';
import { useProjectStore } from '../../stores/projectStore';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import { usePanelHost } from '../../panels';
import { Button } from '../shared/Button';
import { CommandTooltip } from '../shared/CommandTooltip';
import { IconButton } from '../shared/IconButton';
import { Section } from '../shared/Panel';
import { INSPECTOR_SECTION_HEADER_CLASS, propertiesSectionClass } from '../shared/panelAppearance';

const COMPACT_BUTTON_SIZE = 'xs' as const;
const ICON_SIZE = 16;

const ALIGNMENTS: Array<{
  type: AlignmentType;
  labelKey: string;
  commandId: string;
  icon: React.ReactNode;
}> = [
  { type: 'left', labelKey: 'toolbars.main.align_left', commandId: APP_COMMANDS.ARRANGE_ALIGN_LEFT, icon: <AlignStartVertical size={ICON_SIZE} /> },
  { type: 'right', labelKey: 'toolbars.main.align_right', commandId: APP_COMMANDS.ARRANGE_ALIGN_RIGHT, icon: <AlignEndVertical size={ICON_SIZE} /> },
  { type: 'top', labelKey: 'toolbars.main.align_top', commandId: APP_COMMANDS.ARRANGE_ALIGN_TOP, icon: <AlignStartHorizontal size={ICON_SIZE} /> },
  { type: 'bottom', labelKey: 'toolbars.main.align_bottom', commandId: APP_COMMANDS.ARRANGE_ALIGN_BOTTOM, icon: <AlignEndHorizontal size={ICON_SIZE} /> },
  {
    type: 'centers_v',
    labelKey: 'toolbars.main.align_vertical_centers',
    commandId: APP_COMMANDS.ARRANGE_ALIGN_CENTER_VERTICAL,
    icon: <AlignCenterHorizontal size={ICON_SIZE} />,
  },
  {
    type: 'centers_h',
    labelKey: 'toolbars.main.align_horizontal_centers',
    commandId: APP_COMMANDS.ARRANGE_ALIGN_CENTER_HORIZONTAL,
    icon: <AlignCenterVertical size={ICON_SIZE} />,
  },
];

const DISTRIBUTIONS: Array<{
  direction: DistributionDirection;
  labelKey: string;
  commandId: string;
  icon: React.ReactNode;
}> = [
  {
    direction: 'h_centered',
    labelKey: 'toolbars.main.distribute_h_centered',
    commandId: APP_COMMANDS.ARRANGE_DISTRIBUTE_H_CENTERED,
    icon: <AlignHorizontalSpaceAround size={ICON_SIZE} />,
  },
  {
    direction: 'v_centered',
    labelKey: 'toolbars.main.distribute_v_centered',
    commandId: APP_COMMANDS.ARRANGE_DISTRIBUTE_V_CENTERED,
    icon: <AlignVerticalSpaceAround size={ICON_SIZE} />,
  },
];

/** Contextual relationship controls for the current object selection. */
export function SelectionArrangeSection() {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const project = useProjectStore((s) => s.project);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const groupObjects = useProjectStore((s) => s.groupObjects);
  const ungroupObjects = useProjectStore((s) => s.ungroupObjects);
  const alignObjects = useProjectStore((s) => s.alignObjects);
  const distributeObjects = useProjectStore((s) => s.distributeObjects);

  const selectedObjects = project?.objects.filter((object) => selectedObjectIds.includes(object.id)) ?? [];
  const anyLocked = selectedObjects.some((object) => object.locked);
  const isMultiSelection = selectedObjectIds.length >= 2;
  const isSingleGroup =
    selectedObjectIds.length === 1 && selectedObjects[0]?.data.type === 'group';

  if (!isMultiSelection && !isSingleGroup) return null;

  const canGroup = isMultiSelection && !anyLocked;
  const canUngroup = isSingleGroup && !anyLocked;
  const canAlign = isMultiSelection && !anyLocked;
  const canDistribute = selectedObjectIds.length >= 3 && !anyLocked;

  return (
    <Section
      title={t('menus.arrange.label')}
      testId="selection-arrange-section"
      className={propertiesSectionClass(orientation === 'wide')}
    >
      <div className="grid grid-cols-2 gap-1.5">
        <CommandTooltip label={t('toolbars.main.group')} commandId={APP_COMMANDS.ARRANGE_GROUP}>
          <Button
            icon={<Group size={ICON_SIZE} />}
            wrap
            className="w-full"
            disabled={!canGroup}
            onClick={() => void groupObjects(selectedObjectIds)}
          >
            {t('toolbars.main.group')}
          </Button>
        </CommandTooltip>
        <CommandTooltip label={t('toolbars.main.ungroup')} commandId={APP_COMMANDS.ARRANGE_UNGROUP}>
          <Button
            icon={<Ungroup size={ICON_SIZE} />}
            wrap
            className="w-full"
            disabled={!canUngroup}
            onClick={() => void ungroupObjects(selectedObjectIds[0])}
          >
            {t('toolbars.main.ungroup')}
          </Button>
        </CommandTooltip>
      </div>

      {isMultiSelection && (
        <>
          <div className={`${INSPECTOR_SECTION_HEADER_CLASS} mt-1`}>{t('menus.arrange.align')}</div>
          <div className="flex flex-wrap gap-0.5">
            {ALIGNMENTS.map(({ type, labelKey, commandId, icon }) => (
              <IconButton
                key={type}
                size={COMPACT_BUTTON_SIZE}
                icon={icon}
                label={t(labelKey)}
                commandId={commandId}
                disabled={!canAlign}
                onClick={() => void alignObjects(selectedObjectIds, type)}
              />
            ))}
          </div>
        </>
      )}

      {canDistribute && (
        <>
          <div className={`${INSPECTOR_SECTION_HEADER_CLASS} mt-1`}>{t('menus.arrange.distribute')}</div>
          <div className="flex flex-wrap gap-0.5">
            {DISTRIBUTIONS.map(({ direction, labelKey, commandId, icon }) => (
              <IconButton
                key={direction}
                size={COMPACT_BUTTON_SIZE}
                icon={icon}
                label={t(labelKey)}
                commandId={commandId}
                onClick={() => void distributeObjects(selectedObjectIds, direction)}
              />
            ))}
          </div>
        </>
      )}
    </Section>
  );
}
