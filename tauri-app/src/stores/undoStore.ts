import type { Project } from '../types/project';
import { create } from 'zustand';
import { projectService } from '../services/projectService';
import { decorateProject, getDocumentGeneration, useProjectStore } from './projectStore';
import { usePreviewStore } from './previewStore';
import { useNotificationStore } from './notificationStore';
import { wrapBackendError } from '../i18n/errors';
import { useUiStore } from './uiStore';
import { clearPendingEdit } from '../canvas/textEditSession';

interface UndoStoreState {
  canUndo: boolean;
  canRedo: boolean;
  refresh: () => Promise<void>;
  undo: () => Promise<void>;
  redo: () => Promise<void>;
  clear: () => void;
}

// UI selection is not part of the saved project. Layer IDs survive history
// traversal, so we can restore the selection without counting undo steps.
const priorLayers = new Map<string, string | null>();
const reselectOnRedo = new Map<string, string | null>();
let historyGeneration = -1;

export function rememberLayerCreation(id: string, prior: string | null) {
  const generation = getDocumentGeneration();
  if (historyGeneration !== generation) {
    priorLayers.clear();
    historyGeneration = generation;
  }
  reselectOnRedo.clear();
  priorLayers.set(id, prior);
}

function applyHistory(project: Project, redo: boolean) {
  const { project: previous, selectedLayerId, selectedObjectIds } = useProjectStore.getState();
  const layerIds = new Set(project.layers.map(layer => layer.id));
  const objectIds = new Set(project.objects.map(obj => obj.id));
  let active = selectedLayerId;
  if (previous?.metadata.project_id === project.metadata.project_id && historyGeneration === getDocumentGeneration()) {
    if (redo) {
      const oldIds = new Set(previous.layers.map(layer => layer.id));
      const restored = project.layers.find(layer => !oldIds.has(layer.id) &&
        reselectOnRedo.has(layer.id) && reselectOnRedo.get(layer.id) === active);
      if (restored) active = restored.id;
      for (const id of layerIds) reselectOnRedo.delete(id);
    } else if (active && !layerIds.has(active)) {
      const removed = active;
      for (let i = 0; active && !layerIds.has(active) && i < priorLayers.size; i++) {
        active = priorLayers.get(active) ?? null;
      }
      if (priorLayers.has(removed)) reselectOnRedo.set(removed, active);
    }
  }
  useProjectStore.setState({
    project: decorateProject(project),
    selectedLayerId: active && layerIds.has(active) ? active : null,
    selectedObjectIds: selectedObjectIds.filter(id => objectIds.has(id)),
    pendingPaletteColor: null,
  });
}

function clearActiveTextEditForHistory() {
  if (useUiStore.getState().textEditObjectId) {
    clearPendingEdit();
    useUiStore.setState({
      textEditObjectId: null,
      textEditClickPos: null,
      textEditMode: null,
      textEditCaretIndex: null,
    });
  }
}

function isBenignHistoryError(error: unknown, action: 'undo' | 'redo') {
  return String(error).toLowerCase().includes(`nothing to ${action}`);
}

export const useUndoStore = create<UndoStoreState>((set) => ({
  canUndo: false,
  canRedo: false,

  refresh: async () => {
    const generation = getDocumentGeneration();
    try {
      const state = await projectService.getUndoState();
      if (generation !== getDocumentGeneration()) return;
      set({
        canUndo: state.can_undo,
        canRedo: state.can_redo,
      });
    } catch {
      if (generation !== getDocumentGeneration()) return;
      set({ canUndo: false, canRedo: false });
    }
  },

  undo: async () => {
    const generation = getDocumentGeneration();
    try {
      const project = await projectService.undoProject();
      if (generation !== getDocumentGeneration()) return;
      clearActiveTextEditForHistory();
      applyHistory(project, false);
      usePreviewStore.getState().invalidate();
      const state = await projectService.getUndoState();
      if (generation !== getDocumentGeneration()) return;
      set({
        canUndo: state.can_undo,
        canRedo: state.can_redo,
      });
    } catch (error) {
      if (generation !== getDocumentGeneration()) return;
      await useUndoStore.getState().refresh();
      if (!isBenignHistoryError(error, 'undo')) {
        useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
      }
    }
  },

  redo: async () => {
    const generation = getDocumentGeneration();
    try {
      const project = await projectService.redoProject();
      if (generation !== getDocumentGeneration()) return;
      clearActiveTextEditForHistory();
      applyHistory(project, true);
      usePreviewStore.getState().invalidate();
      const state = await projectService.getUndoState();
      if (generation !== getDocumentGeneration()) return;
      set({
        canUndo: state.can_undo,
        canRedo: state.can_redo,
      });
    } catch (error) {
      if (generation !== getDocumentGeneration()) return;
      await useUndoStore.getState().refresh();
      if (!isBenignHistoryError(error, 'redo')) {
        useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
      }
    }
  },

  clear: () => {
    priorLayers.clear();
    reselectOnRedo.clear();
    set({ canUndo: false, canRedo: false });
  },
}));
