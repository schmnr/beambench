import { type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { NodeImmediateAction } from '../../canvas/tools/NodeTool';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore, type NodeSubMode } from '../../stores/uiStore';
import { BezierCurve } from '../../icons';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { INSPECTOR_HELP_TEXT_CLASS } from '../shared/panelAppearance';
import { ContextualToolSection } from './ContextualToolSection';

const ICON_SIZE = 18;

function IconShell({ children }: { children: ReactNode }) {
  return (
    <svg
      width={ICON_SIZE}
      height={ICON_SIZE}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

/** A node handle. The glyph is one colour (the button's), so only a selected mode shows the accent. */
function NodeSquare({ x, y }: { x: number; y: number }) {
  return (
    <rect
      x={x - 2}
      y={y - 2}
      width="4"
      height="4"
      rx="0.5"
      fill="currentColor"
      stroke="none"
    />
  );
}

const SelectMoveIcon = () => (
  <IconShell>
    <path d="m4.5 3.5 6.6 16 2.35-6.9 6.9-2.35Z" fill="currentColor" strokeWidth="1.5" />
    <NodeSquare x={19} y={19} />
  </IconShell>
);

const InsertNodeIcon = () => (
  <IconShell>
    <path d="M3 19.5 Q12 12.5 21 19.5" opacity="0.45" />
    <NodeSquare x={3} y={19.5} />
    <NodeSquare x={21} y={19.5} />
    <g stroke="currentColor" strokeWidth="2.25">
      <line x1="12" y1="3.5" x2="12" y2="12.5" />
      <line x1="7.5" y1="8" x2="16.5" y2="8" />
    </g>
  </IconShell>
);

const InsertMidpointIcon = () => (
  <IconShell>
    <path d="M4 19.5 L20 19.5" opacity="0.45" />
    <NodeSquare x={4} y={19.5} />
    <NodeSquare x={20} y={19.5} />
    <NodeSquare x={12} y={19.5} />
    <g stroke="currentColor" strokeWidth="2.25">
      <line x1="12" y1="3.5" x2="12" y2="12.5" />
      <line x1="7.5" y1="8" x2="16.5" y2="8" />
    </g>
  </IconShell>
);

const BreakAtNodeIcon = () => (
  <IconShell>
    <path d="M2.5 20 Q6 13 8.5 12" opacity="0.45" />
    <path d="M15.5 12 Q18 13 21.5 20" opacity="0.45" />
    <NodeSquare x={8} y={12} />
    <NodeSquare x={16} y={12} />
    <g stroke="currentColor" strokeWidth="1.9">
      <path d="M6.5 5.5 L3.5 8.5 L6.5 11.5" />
      <path d="M17.5 5.5 L20.5 8.5 L17.5 11.5" />
    </g>
  </IconShell>
);

const DeleteNodeIcon = () => (
  <IconShell>
    <path d="M3 19.5 Q12 12.5 21 19.5" opacity="0.45" />
    <NodeSquare x={3} y={19.5} />
    <NodeSquare x={12} y={16} />
    <NodeSquare x={21} y={19.5} />
    <g stroke="currentColor" strokeWidth="2.25">
      <line x1="7.5" y1="8" x2="16.5" y2="8" />
    </g>
  </IconShell>
);

const DeleteSegmentIcon = () => (
  <IconShell>
    <path d="M3 19.5 Q12 12.5 21 19.5" opacity="0.45" strokeDasharray="2.5 2" />
    <NodeSquare x={3} y={19.5} />
    <NodeSquare x={21} y={19.5} />
    <g stroke="currentColor" strokeWidth="2.25">
      <line x1="7.5" y1="8" x2="16.5" y2="8" />
    </g>
  </IconShell>
);

const ToLineIcon = () => (
  <IconShell>
    <path d="M4 12.5 Q12 2.5 20 12.5" opacity="0.45" strokeDasharray="2.5 2" />
    <path d="M4 18 L20 18" stroke="currentColor" strokeWidth="2" />
    <NodeSquare x={4} y={18} />
    <NodeSquare x={20} y={18} />
  </IconShell>
);

const ToSmoothIcon = () => (
  <IconShell>
    <path d="M3 17 C8 5.5 16 5.5 21 17" stroke="currentColor" strokeWidth="2" />
    <line x1="5" y1="8" x2="19" y2="8" opacity="0.55" strokeWidth="1.5" />
    <circle cx="5" cy="8" r="1.5" fill="currentColor" stroke="none" />
    <circle cx="19" cy="8" r="1.5" fill="currentColor" stroke="none" />
    <NodeSquare x={12} y={8} />
  </IconShell>
);

const ToCornerIcon = () => (
  <IconShell>
    <path d="M4 18.5 L12 5.5 L20 18.5" stroke="currentColor" strokeWidth="2" />
    <NodeSquare x={12} y={5.5} />
  </IconShell>
);

const ExtendEndpointIcon = () => (
  <IconShell>
    <path d="M3 20.5 L9 14.5" opacity="0.45" />
    <NodeSquare x={9.5} y={14} />
    <g stroke="currentColor" strokeWidth="2">
      <line x1="12.5" y1="11" x2="19.5" y2="4" />
      <path d="M13.5 4 L19.5 4 L19.5 10" />
    </g>
  </IconShell>
);

const ClosePathIcon = () => (
  <IconShell>
    <path d="M16 5.07 A8 8 0 1 0 19.88 10.6" />
    <NodeSquare x={16} y={5} />
    <NodeSquare x={19.9} y={10.6} />
    <path d="M16 5.07 L19.88 10.6" stroke="currentColor" strokeWidth="2" strokeDasharray="2.5 2" />
  </IconShell>
);

interface NodeModeDefinition {
  mode: NodeSubMode;
  labelKey: string;
  icon: ReactNode;
}

const NODE_MODE_GROUPS: readonly (readonly NodeModeDefinition[])[] = [
  [{ mode: 'select', labelKey: 'toolbars.node_sub.select_move', icon: <SelectMoveIcon /> }],
  [
    { mode: 'insert', labelKey: 'toolbars.node_sub.insert_node', icon: <InsertNodeIcon /> },
    { mode: 'insert_midpoint', labelKey: 'toolbars.node_sub.insert_midpoint', icon: <InsertMidpointIcon /> },
  ],
  [
    { mode: 'break', labelKey: 'toolbars.node_sub.break_at_node', icon: <BreakAtNodeIcon /> },
    { mode: 'delete_node', labelKey: 'toolbars.node_sub.delete_node', icon: <DeleteNodeIcon /> },
    { mode: 'delete_segment', labelKey: 'toolbars.node_sub.delete_segment', icon: <DeleteSegmentIcon /> },
  ],
  [
    { mode: 'to_line', labelKey: 'toolbars.node_sub.convert_to_line', icon: <ToLineIcon /> },
    { mode: 'to_smooth', labelKey: 'toolbars.node_sub.convert_to_smooth', icon: <ToSmoothIcon /> },
    { mode: 'to_corner', labelKey: 'toolbars.node_sub.convert_to_corner', icon: <ToCornerIcon /> },
  ],
  [{ mode: 'extend', labelKey: 'toolbars.node_sub.extend_to_intersection', icon: <ExtendEndpointIcon /> }],
];

const NODE_MODES = NODE_MODE_GROUPS.flat();

function dispatchImmediateAction(action: NodeImmediateAction) {
  window.dispatchEvent(new CustomEvent('bb:node-immediate-action', { detail: action }));
}

const MODE_BUTTON_SIZE = 'sm' as const;
const CLOSE_OPEN_ACTION: NodeImmediateAction = 'close_open';

export function NodeEditingSection({ className }: { className?: string }) {
  const { t } = useTranslation();
  const nodeSubMode = useUiStore((state) => state.nodeSubMode);
  const nodeEditOpenPathObjectId = useUiStore((state) => state.nodeEditOpenPathObjectId);
  const setNodeSubMode = useUiStore((state) => state.setNodeSubMode);
  const project = useProjectStore((state) => state.project);
  const selectedObjectIds = useProjectStore((state) => state.selectedObjectIds);
  const selectedObject = selectedObjectIds.length === 1
    ? project?.objects.find((object) => object.id === selectedObjectIds[0]) ?? null
    : null;
  const activeMode = NODE_MODES.find((mode) => mode.mode === nodeSubMode) ?? NODE_MODES[0];
  const canClosePath = selectedObject?.data.type === 'vector_path'
    && nodeEditOpenPathObjectId === selectedObject.id
    && !selectedObject.locked;

  return (
    <ContextualToolSection
      title={t('toolbars.creation.node_edit')}
      icon={<BezierCurve size={16} />}
      testId="node-editing-section"
      className={className}
    >
      {/* Shortcut letters are part of each mode's name; no command exists for them. */}
      <div className="flex flex-wrap gap-x-2 gap-y-1" role="toolbar" aria-label={t('toolbars.creation.node_edit')}>
        {NODE_MODE_GROUPS.map((group) => (
          <div key={group[0].mode} className="flex gap-0.5">
            {group.map((mode) => (
              <IconButton
                key={mode.mode}
                size={MODE_BUTTON_SIZE}
                icon={mode.icon}
                label={t(mode.labelKey)}
                pressed={nodeSubMode === mode.mode}
                onClick={() => setNodeSubMode(mode.mode)}
              />
            ))}
          </div>
        ))}
      </div>

      <div className={`flex items-center gap-2 ${INSPECTOR_HELP_TEXT_CLASS}`}>
        <span aria-hidden="true" className="flex shrink-0">{activeMode.icon}</span>
        <span className="text-label font-medium text-bb-text-soft">{t(activeMode.labelKey)}</span>
      </div>

      <Button
        icon={<ClosePathIcon />}
        className="w-full"
        disabled={!canClosePath}
        onClick={() => dispatchImmediateAction(CLOSE_OPEN_ACTION)}
      >
        {t('toolbars.node_sub.close_path')}
      </Button>
    </ContextualToolSection>
  );
}
