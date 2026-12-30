import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { getAnchorOffset } from '../shared/transformFields';
import { getCachedTransformedBoundsWorld } from '../../canvas/transformedBounds';
import { getCombinedBounds } from '../../canvas/alignment';
import type { Project } from '../../types/project';
import type { MachineProfile, MachineStatus } from '../../types/machine';

export function relativeFrameRange(project: Project, selection: string[] | null) {
  const output = new Set(project.layers.filter(l => l.enabled && !l.is_tool_layer &&
    l.entries.some(e => e.output_enabled !== false && e.operation !== 'tool')).map(l => l.id));
  const selected = selection && new Set(selection);
  if (selected) {
    const objects = new Map(project.objects.map(obj => [obj.id, obj]));
    for (const id of selected) {
      const parent = objects.get(id);
      if (!parent?.visible) continue;
      const data = parent.data;
      if (data?.type === 'group') for (const child of data.children) selected.add(child);
    }
  }
  const boxes = project.objects.filter(obj => obj.visible && (selected
    ? selected.has(obj.id)
    : output.has(obj.layer_id) && obj.data.type !== 'group')).map(getCachedTransformedBoundsWorld);
  if (!boxes.length) return null;
  const {min, max} = getCombinedBounds(boxes);
  const width = max.x - min.x;
  const height = max.y - min.y;
  const { ax, ay } = getAnchorOffset(project.job_origin, width, height);
  const x = project.workspace.origin === 'top_right' ? ax - width : -ax;
  const y = project.workspace.origin === 'bottom_left' ? ay - height : -ay;
  return { x, y, width, height };
}

interface Props {
  project: Project;
  selection: string[] | null;
  status: MachineStatus | null;
  profile: MachineProfile;
  powered: boolean;
  scale: number;
}

export function FramePlacement({ project, selection, status, scale, powered, profile }: Props) {
  const {t} = useTranslation();
  const range = useMemo(() => relativeFrameRange(project, selection), [project, selection]);
  const target = project.start_from === 'user_origin' ? project.user_origin :
    status && !status.position_unavailable && !status.work_position_unavailable && status.work_position
      ? [status.work_position.x * scale, status.work_position.y * scale] : null;
  if (!range || !target) return null;
  const pointer = powered && profile.enable_laser_offset;
  const x = target[0] + range.x + (pointer ? profile.laser_offset_x : 0);
  const y = target[1] + range.y + (pointer ? profile.laser_offset_y : 0);
  const mx = status?.work_position && status.machine_position && x + (status.machine_position.x - status.work_position.x) * scale;
  const my = status?.work_position && status.machine_position && y + (status.machine_position.y - status.work_position.y) * scale;
  const crossing = status && !status.position_unavailable && !status.machine_position_unavailable &&
    !status.work_position_unavailable && mx != null && my != null &&
    ((mx < -0.000001 && mx + range.width > 0.000001) || (my < -0.000001 && my + range.height > 0.000001));
  const formatRange = (axis: string, lo: number, length: number) =>
    `${axis} ${lo.toFixed(3)} … ${(lo + length).toFixed(3)} mm`;
  return <div className="text-hint text-bb-text-muted">
    {t('workshop.frame_estimate')}
    <div className="font-mono">{formatRange('X', x, range.width)}</div>
    <div className="font-mono">{formatRange('Y', y, range.height)}</div>
    {crossing && <div className="text-bb-warning-fg">{t('workshop.crossing')}</div>}
  </div>;
}
