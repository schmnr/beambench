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
import { IconButton } from '../shared/IconButton';
import { Section } from '../shared/Panel';
import { propertiesSectionClass } from '../shared/panelAppearance';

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
      <div className="flex flex-wrap items-center justify-center gap-0.5">
        <IconButton size={COMPACT_BUTTON_SIZE} icon={<Group size={ICON_SIZE} />}
          label={t('toolbars.main.group')} commandId={APP_COMMANDS.ARRANGE_GROUP}
          disabled={!canGroup} onClick={() => void groupObjects(selectedObjectIds)} />
        <IconButton size={COMPACT_BUTTON_SIZE} icon={<Ungroup size={ICON_SIZE} />}
          label={t('toolbars.main.ungroup')} commandId={APP_COMMANDS.ARRANGE_UNGROUP}
          disabled={!canUngroup} onClick={() => void ungroupObjects(selectedObjectIds[0])} />
        {canDistribute && (
          <div role="group" aria-label={t('menus.arrange.distribute')}
            className="ml-1 flex items-center gap-0.5 border-l border-bb-border pl-1.5">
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
        )}
      </div>
      {isMultiSelection && (
        <div role="group" aria-label={t('menus.arrange.align')} className="flex flex-wrap items-center justify-center gap-0.5">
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
      )}
    </Section>
  );
}
