import type { Project, ProjectObject } from '../types/project';

function isToolLikeObject(project: Project, object: ProjectObject): boolean {
  const layer = project.layers.find((candidate) => candidate.id === object.layer_id);
  return Boolean(layer?.is_tool_layer)
    || (object.data.type === 'vector_path' && object.data.ruler_guide_axis != null);
}

export function isProjectObjectVisible(project: Project, object: ProjectObject): boolean {
  if (!object.visible) return false;
  return project.layers.find((layer) => layer.id === object.layer_id)?.visible !== false;
}

export function findParentGroupId(project: Project, objectId: string): string | null {
  for (const object of project.objects) {
    if (object.data.type === 'group' && object.data.children.includes(objectId)) {
      return object.id;
    }
  }
  return null;
}

export function collectGroupDescendantIds(project: Project, groupId: string): string[] {
  const descendants: string[] = [];
  collectGroupDescendants(project, groupId, descendants, new Set([groupId]));
  return descendants;
}

export function isObjectWithinGroup(project: Project, objectId: string, groupId: string): boolean {
  return objectId === groupId || collectGroupDescendantIds(project, groupId).includes(objectId);
}

/** Resolve a hit to the object selectable at the current group-isolation depth. */
export function selectionBoundaryObjectId(
  project: Project,
  objectId: string,
  isolationRootId: string | null,
): string | null {
  if (!isolationRootId) return topLevelArrangementObjectId(project, objectId);
  if (objectId === isolationRootId || !isObjectWithinGroup(project, objectId, isolationRootId)) return null;

  let current = objectId;
  const seen = new Set<string>();
  while (!seen.has(current)) {
    seen.add(current);
    const parentId = findParentGroupId(project, current);
    if (!parentId || parentId === isolationRootId) return current;
    current = parentId;
  }
  return null;
}

export function topLevelArrangementObjectId(project: Project, objectId: string): string {
  let current = objectId;
  while (true) {
    const parentId = findParentGroupId(project, current);
    if (!parentId) return current;
    current = parentId;
  }
}

/**
 * The objects to arrange. Each stands for the outermost group it is in, or for
 * the group inside `isolationRootId` while that group is open for editing.
 */
export function normalizeArrangementSelection(
  project: Project,
  objectIds: string[],
  isolationRootId: string | null = null,
): string[] {
  const seen = new Set<string>();
  const normalized: string[] = [];
  for (const objectId of objectIds) {
    const object = project.objects.find((candidate) => candidate.id === objectId);
    if (!object || !isProjectObjectVisible(project, object) || isToolLikeObject(project, object)) continue;
    const promoted = selectionBoundaryObjectId(project, objectId, isolationRootId);
    if (!promoted || seen.has(promoted)) continue;
    seen.add(promoted);
    normalized.push(promoted);
  }
  return normalized;
}

/**
 * Selection-side normalization: validates the IDs exist, promotes group children
 * to their top-level parent, and dedupes. Unlike `normalizeArrangementSelection`,
 * this keeps tool-layer objects and ruler guides — they are valid selection targets
 * (they just don't participate in arrange/align operations).
 */
export function normalizeSelectionMembers(project: Project, objectIds: string[]): string[] {
  return normalizeSelectionMembersWithinIsolation(project, objectIds, null);
}

export function normalizeSelectionMembersWithinIsolation(
  project: Project,
  objectIds: string[],
  isolationRootId: string | null,
): string[] {
  const seen = new Set<string>();
  const normalized: string[] = [];
  for (const objectId of objectIds) {
    const object = project.objects.find((candidate) => candidate.id === objectId);
    if (!object || !isProjectObjectVisible(project, object)) continue;
    const promoted = selectionBoundaryObjectId(project, objectId, isolationRootId);
    if (!promoted) continue;
    if (seen.has(promoted)) continue;
    seen.add(promoted);
    normalized.push(promoted);
  }
  return normalized;
}

function collectGroupDescendants(project: Project, objectId: string, output: string[], seen: Set<string>): void {
  const object = project.objects.find((candidate) => candidate.id === objectId);
  if (!object || object.data.type !== 'group') return;
  for (const childId of object.data.children) {
    if (seen.has(childId)) continue;
    seen.add(childId);
    output.push(childId);
    collectGroupDescendants(project, childId, output, seen);
  }
}

export function expandArrangementSelectionMembers(
  project: Project,
  objectIds: string[],
  isolationRootId: string | null = null,
): string[] {
  const expanded: string[] = [];
  const seen = new Set<string>();
  for (const rootId of normalizeArrangementSelection(project, objectIds, isolationRootId)) {
    if (!seen.has(rootId)) {
      seen.add(rootId);
      expanded.push(rootId);
    }
    collectGroupDescendants(project, rootId, expanded, seen);
  }
  return expanded;
}

/**
 * The selection plus every object inside selected groups. Inside an isolated
 * group, members stay members: only what is selected there is expanded.
 */
export function expandSelectionMembers(
  project: Project,
  objectIds: string[],
  isolationRootId: string | null = null,
): string[] {
  const expanded: string[] = [];
  const seen = new Set<string>();
  for (const rootId of normalizeSelectionMembersWithinIsolation(project, objectIds, isolationRootId)) {
    if (!seen.has(rootId)) {
      seen.add(rootId);
      expanded.push(rootId);
    }
    collectGroupDescendants(project, rootId, expanded, seen);
  }
  return expanded;
}

export function resolveArrangementAnchorId(
  project: Project,
  objectIds: string[],
  isolationRootId: string | null = null,
): string | null {
  const normalized = normalizeArrangementSelection(project, objectIds, isolationRootId);
  return normalized.length > 0 ? normalized[normalized.length - 1] : null;
}

/**
 * What the selection puts on a layer. A group is only a frame, so it stands
 * for the artwork inside it; an empty group stands for itself.
 */
export function selectionArtwork(project: Project, objects: ProjectObject[]): ProjectObject[] {
  const artwork = new Map<string, ProjectObject>();
  for (const object of objects) {
    if (object.data.type !== 'group') {
      artwork.set(object.id, object);
      continue;
    }
    for (const memberId of collectGroupDescendantIds(project, object.id)) {
      const member = project.objects.find((candidate) => candidate.id === memberId);
      if (member && member.data.type !== 'group') artwork.set(member.id, member);
    }
  }
  return artwork.size > 0 ? [...artwork.values()] : objects;
}
