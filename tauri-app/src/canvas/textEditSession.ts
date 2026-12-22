import { useProjectStore } from '../stores/projectStore';
import type { ProjectObject } from '../types/project';
import { variableTextAfterEdit } from '../utils/variableTextEdit';

interface PendingEdit {
  objectId: string;
  content: string;
  initialContent: string;
}

let pendingEdit: PendingEdit | null = null;
let commitPromise: Promise<boolean> | null = null;
const deletingEmptyObjectIds = new Set<string>();
const pendingEditListeners = new Set<() => void>();

function notifyPendingEditListeners(): void {
  for (const listener of pendingEditListeners) listener();
}

/** Subscribe UI surfaces that mirror the active inline text draft. */
export function subscribePendingTextEdit(listener: () => void): () => void {
  pendingEditListeners.add(listener);
  return () => pendingEditListeners.delete(listener);
}

/** Called by TextEditOverlay on mount. */
export function setPendingEdit(objectId: string, initialContent: string): void {
  if (pendingEdit?.objectId === objectId) return;
  pendingEdit = { objectId, content: initialContent, initialContent };
  notifyPendingEditListeners();
}

/** Called by TextEditOverlay on every keystroke. */
export function updatePendingContent(content: string): void {
  if (pendingEdit) {
    pendingEdit.content = content;
    notifyPendingEditListeners();
  }
}

/** Clear pending edit tracking (on unmount). */
export function clearPendingEdit(): void {
  pendingEdit = null;
  notifyPendingEditListeners();
}

export function hasPendingTextEdit(): boolean {
  return pendingEdit !== null;
}

/** Release mount ownership without discarding unsaved content. */
export function releasePendingEdit(objectId?: string): void {
  if (!pendingEdit) return;
  if (objectId && pendingEdit.objectId !== objectId) return;
  if (pendingEdit.content === pendingEdit.initialContent) {
    pendingEdit = null;
    notifyPendingEditListeners();
  }
}

/** Update baseline initialContent after an external save (e.g. TextPropertiesPanel style patch)
 *  already persisted the current pending content alongside typography changes. */
export function syncPendingInitialContent(objectId: string, savedContent: string): void {
  if (!pendingEdit || pendingEdit.objectId !== objectId) return;
  pendingEdit = { ...pendingEdit, initialContent: savedContent };
  notifyPendingEditListeners();
}

/** Check whether an object or any ancestor group containing it is locked. */
export function isObjectOrAncestorLocked(objectId: string, objects: ProjectObject[]): boolean {
  const byId = new Map(objects.map((o) => [o.id, o]));
  const target = byId.get(objectId);
  if (!target) return false;
  if (target.locked) return true;
  const visited = new Set<string>([objectId]);
  let currentId = objectId;
  while (true) {
    let parent: ProjectObject | undefined;
    for (const obj of objects) {
      if (obj.data.type === 'group' && obj.data.children.includes(currentId)) {
        parent = obj;
        break;
      }
    }
    if (!parent || visited.has(parent.id)) break;
    if (parent.locked) return true;
    visited.add(parent.id);
    currentId = parent.id;
  }
  return false;
}

/** Remove a brand-new empty text object at most once across concurrent close paths. */
export async function deleteNewEmptyTextOnce(objectId: string): Promise<void> {
  if (deletingEmptyObjectIds.has(objectId)) return;
  deletingEmptyObjectIds.add(objectId);
  try {
    await useProjectStore.getState().removeObject(objectId);
  } finally {
    deletingEmptyObjectIds.delete(objectId);
  }
}

/**
 * Commit the current pending edit to the backend.
 * Called explicitly before any session transition — NOT reliant on blur.
 * Returns false when persistence fails so callers can preserve or recover
 * the edit session instead of discarding unsaved content.
 *
 * Reads LATEST textData from the project store at commit time, only
 * overriding `content`. This ensures toolbar changes (font, alignment,
 * etc.) made during the edit session are preserved.
 */
export async function commitPendingTextEdit(): Promise<boolean> {
  if (!pendingEdit) return true;
  if (commitPromise) return commitPromise;

  const MAX_FLUSH_ATTEMPTS = 5;
  commitPromise = (async () => {
    for (let attempt = 0; attempt < MAX_FLUSH_ATTEMPTS; attempt++) {
      const activeEdit: PendingEdit | null = pendingEdit;
      if (!activeEdit) return true;
      const objectId: string = activeEdit.objectId;
      const content: string = activeEdit.content;
      const initialContent: string = activeEdit.initialContent;
      if (content === initialContent) {
        pendingEdit = null;
        notifyPendingEditListeners();
        return true;
      }

      const project = useProjectStore.getState().project;
      const obj = project?.objects?.find((o: ProjectObject) => o.id === objectId);
      if (!obj || obj.data.type !== 'text') {
        pendingEdit = null;
        notifyPendingEditListeners();
        return true;
      }
      const textData = obj.data;

      const saved = await useProjectStore.getState().updateObjectData(
        objectId,
        { ...textData, content, variable_text: variableTextAfterEdit(content, textData.variable_text) },
      );
      if (!saved) {
        return false;
      }

      if (!pendingEdit || pendingEdit.objectId !== objectId) {
        return true;
      }

      if (pendingEdit.content === content) {
        pendingEdit = null;
        notifyPendingEditListeners();
        return true;
      }

      // User typed additional characters while IPC was in flight; advance
      // baseline and loop to flush the latest content instead of aborting.
      pendingEdit = {
        ...pendingEdit,
        initialContent: content,
      };
      notifyPendingEditListeners();
    }
    return false;
  })();

  try {
    return await commitPromise;
  } finally {
    commitPromise = null;
  }
}

/** Return the current pending content (or null if no pending edit). */
export function getPendingContent(): string | null {
  return pendingEdit?.content ?? null;
}

export function getPendingContentForObject(objectId: string): string | null {
  return pendingEdit?.objectId === objectId ? pendingEdit.content : null;
}

/** Discard pending edit without saving (for Escape / cancel). */
export function discardPendingTextEdit(): void {
  pendingEdit = null;
  notifyPendingEditListeners();
}

/**
 * Synchronous check for "brand-new text with no content". Callers invoke
 * this BEFORE committing/clearing state so pendingEdit still reflects what
 * the user typed — otherwise a race with `commitPendingTextEdit` (which
 * clears pendingEdit) could mis-read stale/empty project state.
 */
export function isNewEmptyText(objectId: string | null, mode: string | null): boolean {
  if (!objectId || mode !== 'new') return false;
  const pendingContent = pendingEdit?.objectId === objectId ? pendingEdit.content : null;
  if (pendingContent !== null) return pendingContent.trim() === '';
  const project = useProjectStore.getState().project;
  const obj = project?.objects?.find((o) => o.id === objectId);
  if (obj && obj.data.type === 'text') {
    return obj.data.content.trim() === '';
  }
  return false;
}

/**
 * Remove the edited text object if it was just-created (mode 'new') and
 * has no content at the moment this is called. Safe to invoke at any
 * point, but callers who commit first should use `isNewEmptyText` BEFORE
 * committing and then `removeObject` after, to avoid racing the commit.
 */
export async function maybeDeleteNewEmptyText(
  objectId: string | null,
  mode: string | null,
): Promise<boolean> {
  if (!isNewEmptyText(objectId, mode)) return false;
  await useProjectStore.getState().removeObject(objectId!);
  return true;
}
