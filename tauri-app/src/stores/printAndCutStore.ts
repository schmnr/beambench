import { create } from 'zustand';
import {
  printAndCutService,
  type PrintAndCutMode,
  type PrintAndCutStateSnapshot,
} from '../services/printAndCutService';
import { usePreviewStore } from './previewStore';

interface PrintAndCutStoreState {
  state: PrintAndCutStateSnapshot | null;
  loading: boolean;
  error: string | null;
  fetchState: () => Promise<PrintAndCutStateSnapshot | null>;
  applyState: (snapshot: PrintAndCutStateSnapshot) => void;
  setTarget: (slot: 1 | 2, xMm: number, yMm: number) => Promise<PrintAndCutStateSnapshot>;
  captureMachinePosition: (
    slot: 1 | 2,
    xMm?: number | null,
    yMm?: number | null,
  ) => Promise<PrintAndCutStateSnapshot>;
  activate: (mode: PrintAndCutMode) => Promise<PrintAndCutStateSnapshot>;
  clear: () => Promise<PrintAndCutStateSnapshot>;
}

export const usePrintAndCutStore = create<PrintAndCutStoreState>((set) => ({
  state: null,
  loading: false,
  error: null,

  fetchState: async () => {
    try {
      const snapshot = await printAndCutService.getState();
      set({ state: snapshot, error: null });
      return snapshot;
    } catch {
      return null;
    }
  },

  applyState: (snapshot) => {
    set({ state: snapshot, error: null });
  },

  setTarget: async (slot, xMm, yMm) => {
    set({ loading: true, error: null });
    try {
      const snapshot = await printAndCutService.setTarget(slot, xMm, yMm);
      set({ state: snapshot, loading: false, error: null });
      return snapshot;
    } catch (err) {
      const message = String(err);
      set({ loading: false, error: message });
      throw err;
    }
  },

  captureMachinePosition: async (slot, xMm, yMm) => {
    set({ loading: true, error: null });
    try {
      const snapshot = await printAndCutService.captureMachinePosition(slot, xMm, yMm);
      set({ state: snapshot, loading: false, error: null });
      return snapshot;
    } catch (err) {
      const message = String(err);
      set({ loading: false, error: message });
      throw err;
    }
  },

  activate: async (mode) => {
    set({ loading: true, error: null });
    try {
      const snapshot = await printAndCutService.activate(mode);
      set({ state: snapshot, loading: false, error: null });
      usePreviewStore.getState().invalidate();
      return snapshot;
    } catch (err) {
      const message = String(err);
      set({ loading: false, error: message });
      throw err;
    }
  },

  clear: async () => {
    set({ loading: true, error: null });
    try {
      const snapshot = await printAndCutService.clear();
      set({ state: snapshot, loading: false, error: null });
      usePreviewStore.getState().invalidate();
      return snapshot;
    } catch (err) {
      const message = String(err);
      set({ loading: false, error: message });
      throw err;
    }
  },
}));
