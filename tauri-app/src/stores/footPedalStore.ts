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
  allowAdvisories: boolean;
  /** Pending toggle call in flight. */
  busy: boolean;
  armRequested: boolean;
  /** Monotonic counter bumped when `galvo.io.foot_pedal_triggered` arrives while armed. */
  triggerNonce: number;
  setArmed: (armed: boolean, allowAdvisories?: boolean) => Promise<void>;
  /** Synchronize armed state pushed from backend events without re-invoking IPC. */
  applyBackendArmed: (armed: boolean) => void;
  /** Record a foot-pedal trigger event from the backend when armed. */
  notifyTrigger: () => void;
  /** Disarm locally and inform the backend (best-effort). */
  disarm: (notify?: boolean) => void;
}

export const useFootPedalStore = create<FootPedalState>((set, get) => ({
  armed: false,
  allowAdvisories: false,
  busy: false,
  armRequested: false,
  triggerNonce: 0,

  setArmed: async (armed, allowAdvisories = false) => {
    if (get().busy) {
      if (!armed) get().disarm();
      return;
    }
    set({ busy: true, armRequested: armed, armed: false });
    try {
      const confirmed = await machineService.setGalvoFootPedalArmed(armed);
      // A stop or unmount can overtake the IPC request. Send a final
      // disarm after the late confirmation, even if an earlier one ran.
      if (confirmed && !get().armRequested) {
        await machineService.setGalvoFootPedalArmed(false);
      } else {
        set({ armed: confirmed && armed, allowAdvisories: confirmed && armed && allowAdvisories });
      }
    } catch (error) {
      set({ armed: false });
      useNotificationStore
        .getState()
        .push(error instanceof Error ? error.message : String(error), 'warning');
    } finally {
      set({ busy: false, armRequested: false });
    }
  },

  applyBackendArmed: (armed) => {
    // Only the local arm request can grant permission to start. Delayed
    // backend notifications must never re-arm after a disarm.
    if (!armed) set({ armed: false, allowAdvisories: false, armRequested: false });
  },

  notifyTrigger: () => {
    if (!get().armed) return;
    set((state) => ({ triggerNonce: state.triggerNonce + 1 }));
  },

  disarm: (notify = false) => {
    if (!get().armed && !get().armRequested) return;
    set({ armed: false, allowAdvisories: false, armRequested: false });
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
