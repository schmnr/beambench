import { computeTransformedBoundsWorld } from '../canvas/alignment';
import type { Bounds, Point2D, Project, ProjectObject } from '../types/project';
import { effectiveTransformLocks } from './transformLocks';

export function planArtworkRecovery(project: Project, sourceId: string) {
  const { bed_width_mm: bedW, bed_height_mm: bedH } = project.workspace;
  if (![bedW, bedH].every((n) => Number.isFinite(n) && n > 0)) return null;

  // A planning error identifies one path, even if the user placed a whole group.
  const objects = new Map(project.objects.map((o) => [o.id, o]));
  const parents = new Map<string, string>();
  for (const object of project.objects) {
    if (object.data.type !== 'group') continue;
    for (const child of object.data.children) {
      if (parents.has(child)) return null;
      parents.set(child, object.id);
    }
  }
  if (!objects.has(sourceId)) return null;
  let rootId = sourceId;
  const ancestors = new Set<string>();
  while (parents.has(rootId)) {
    if (ancestors.has(rootId)) return null;
    ancestors.add(rootId);
    rootId = parents.get(rootId)!;
  }

  // Older files can have stale group frames. Use the transformed leaves, and
  // let the batch edit rebuild group frames instead of transforming them twice.
  const members: ProjectObject[] = [];
  const leaves: ProjectObject[] = [];
  const pending = [rootId];
  const bounds: Bounds = { min: { x: Infinity, y: Infinity }, max: { x: -Infinity, y: -Infinity } };
  while (pending.length) {
    const object = objects.get(pending.pop()!);
    if (!object) return null;
    members.push(object);
    if (object.data.type === 'group') {
      for (const child of object.data.children) pending.push(child);
      continue;
    }
    leaves.push(object);
    const { min, max } = computeTransformedBoundsWorld(object);
    bounds.min.x = Math.min(bounds.min.x, min.x);
    bounds.min.y = Math.min(bounds.min.y, min.y);
    bounds.max.x = Math.max(bounds.max.x, max.x);
    bounds.max.y = Math.max(bounds.max.y, max.y);
  }

  const { min, max } = bounds;
  const width = max.x - min.x;
  const height = max.y - min.y;
  if (![width, height].every((n) => Number.isFinite(n) && n >= 0)) return null;
  // Travel or overscan can exceed the bed even when the artwork fits.
  if (min.x >= 0 && min.y >= 0 && max.x <= bedW && max.y <= bedH) return null;

  const scale = Math.min(1, width ? bedW / width : 1, height ? bedH / height : 1);
  const place = (start: number, size: number, bed: number) => {
    const room = Math.max(0, bed - size * scale);
    return scale < 1 ? room / 2 : Math.max(0, Math.min(start, room));
  };
  const x = place(min.x, width, bedW);
  const y = place(min.y, height, bedH);
  const target = { min: { x, y }, max: { x: x + width * scale, y: y + height * scale } };

  const locks = effectiveTransformLocks(members);
  const editable = locks.move_enabled && (scale === 1 || locks.size_enabled) && members.every((o) => {
    const layer = project.layers.find((l) => l.id === o.layer_id);
    return !o.locked && o.visible && layer?.visible && !layer.is_tool_layer
      && o.data.type !== 'virtual_clone'
      && !(o.data.type === 'vector_path' && o.data.ruler_guide_axis);
  });
  const entries = editable ? leaves.map(({ id, bounds: raw, transform: { tx, ty } }) => {
    // The object transform is applied around its center *after* the bounds edit.
    const fit = (p: Point2D) => ({
      x: x + (p.x - min.x) * scale + tx * (scale - 1),
      y: y + (p.y - min.y) * scale + ty * (scale - 1),
    });
    return { id, bounds: { min: fit(raw.min), max: fit(raw.max) } };
  }) : null;
  return { project, rootId, grouped: members.length > 1, bounds, target, scale, entries };
}

export type ArtworkRecovery = NonNullable<ReturnType<typeof planArtworkRecovery>>;
