import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { getAnchorOffset } from '../shared/transformFields';
import { getCachedTransformedBoundsWorld } from '../../canvas/transformedBounds';
import { getCombinedBounds } from '../../canvas/alignment';
import type { Project } from '../../types/project';
import type { MachineProfile, MachineStatus } from '../../types/machine';

function outline(project: Project, id: string) {
  const object = project.objects.find(o => o.id === id && o.visible);
  if (!object || !project.layers.some(l => l.id === object.layer_id && l.visible && l.is_tool_layer)) return null;
  const data = object.data;
  if (data.type !== 'shape' && !(data.type === 'vector_path' && data.closed && !data.ruler_guide_axis)) return null;
  const box = getCachedTransformedBoundsWorld(object);
  const width = box.max.x - box.min.x;
  const height = box.max.y - box.min.y;
  return Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0 ? box : null;
}

export function OriginGuide({ project, selection, disabled, onChange }: {
  project: Project; selection: string[]; disabled: boolean; onChange: (id: string | null) => void;
}) {
  const { t } = useTranslation();
  const active = project.origin_guide;
  const id = active ?? (selection.length === 1 ? selection[0] : null);
  const box = id ? outline(project, id) : null;
  if (!active && !box) return null;
  const job = relativeFrameRange(project, null);
  const dimensions = (width: number, height: number) => width.toFixed(2) + ' × ' + height.toFixed(2) + ' mm';
  return <div className="space-y-1 text-hint">
    <label className="flex items-center gap-2 text-label">
      <input type="checkbox" checked={!!active} disabled={disabled}
        onChange={() => onChange(active ? null : id)} />
      {t('workshop.fixture_reference')}
    </label>
    <p className="text-bb-text-muted">{t('workshop.fixture_help')}</p>
    <p className={box ? 'font-mono' : 'text-bb-warning-fg'}>
      {t('workshop.fixture_bounds')} · {box ? dimensions(box.max.x-box.min.x, box.max.y-box.min.y) : '—'}
    </p>
    {job && <p className="font-mono">{t('workshop.job_bounds')} · {dimensions(job.width, job.height)}</p>}
  </div>;
}

export function relativeFrameRange(project: Project, selection: string[] | null) {
  const output = new Set(project.layers.filter(l => l.enabled && !l.is_tool_layer &&
    l.entries.some(e => e.output_enabled !== false && e.operation !== 'tool')).map(l => l.id));
  const guide = project.start_from === 'user_origin' ? project.origin_guide : null;
  const reference = guide ? outline(project, guide) : null;
  if (guide && !reference) return null;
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
    ? selected.has(obj.id) && (!guide || (output.has(obj.layer_id) && obj.data.type !== 'group'))
    : output.has(obj.layer_id) && obj.data.type !== 'group')).map(getCachedTransformedBoundsWorld);
  if (!boxes.length) return null;
  const {min, max} = getCombinedBounds(boxes);
  const width = max.x - min.x;
  const height = max.y - min.y;
  const anchor = reference ?? {min, max};
  const { ax, ay } = getAnchorOffset(project.job_origin, anchor.max.x - anchor.min.x, anchor.max.y - anchor.min.y);
  const dx = anchor.min.x + ax - min.x;
  const dy = anchor.min.y + ay - min.y;
  const x = project.workspace.origin === 'top_right' ? dx - width : -dx;
  const y = project.workspace.origin === 'bottom_left' ? dy - height : -dy;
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
