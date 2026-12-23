import { create } from 'zustand';
import i18n from '../i18n';
import { machineService } from '../services/machineService';
import { useNotificationStore } from './notificationStore';

interface FootPedalState {
  /**
   * True while the backend is actively watching the configured galvo start
   * input pin and the Laser panel will launch the next part on a foot-pedal
   * trigger. Never persisted across app restarts.
   */
  armed: boolean;
  /** Pending toggle call in flight. */
  busy: boolean;
  /** Monotonic counter bumped when `galvo.io.foot_pedal_triggered` arrives while armed. */
  triggerNonce: number;
  setArmed: (armed: boolean) => Promise<void>;
  /** Synchronize armed state pushed from backend events without re-invoking IPC. */
  applyBackendArmed: (armed: boolean) => void;
  /** Record a foot-pedal trigger event from the backend when armed. */
  notifyTrigger: () => void;
  /** Disarm locally and inform the backend (best-effort). */
  disarm: (notify?: boolean) => void;
}

export const useFootPedalStore = create<FootPedalState>((set, get) => ({
  armed: false,
  busy: false,
  triggerNonce: 0,

  setArmed: async (armed) => {
    set({ busy: true });
    try {
      const confirmed = await machineService.setGalvoFootPedalArmed(armed);
      set({ armed: confirmed });
    } catch (error) {
      set({ armed: false });
      useNotificationStore
        .getState()
        .push(error instanceof Error ? error.message : String(error), 'warning');
    } finally {
      set({ busy: false });
    }
  },

  applyBackendArmed: (armed) => {
    if (get().armed !== armed) {
      set({ armed });
    }
  },

  notifyTrigger: () => {
    if (!get().armed) return;
    set((state) => ({ triggerNonce: state.triggerNonce + 1 }));
  },

  disarm: (notify = false) => {
    const wasArmed = get().armed;
    if (!wasArmed) return;
    set({ armed: false });
    void machineService.setGalvoFootPedalArmed(false).catch(() => undefined);
    if (notify) {
      useNotificationStore
        .getState()
        .push(i18n.t('notifications.galvo_foot_pedal_disarmed'), 'warning', {
          autoDismissMs: null,
        });
    }
  },
}));
