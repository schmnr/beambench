import type { SessionJobOptions } from '../types/jobOptions';
import { create } from 'zustand';
import i18n from '../i18n';
import { useNotificationStore } from './notificationStore';

/** The shortest and longest wait before the next part starts by itself. */
export const AUTO_START_MIN_SECS = 1;
export const AUTO_START_MAX_SECS = 600;

interface Countdown {
  /** When the next part starts, as a `Date.now()` time. */
  endsAt: number;
  /** The part that will start. */
  number: number;
  wanted: number;
}

interface AutoStartState {
  /**
   * Start the next part of a counted run without a button press. Lives only
   * in this session: it is off after every app start and is never saved in a
   * project, so a file from someone else cannot arm it.
   */
  enabled: boolean;
  repeatOptions: (SessionJobOptions & { allowAdvisories: boolean }) | null;
  delaySecs: number;
  countdown: Countdown | null;
  allowAdvisories: boolean;
  setEnabled: (enabled: boolean, allowAdvisories?: boolean) => void;
  setDelaySecs: (secs: number) => void;
  /**
   * A counted part ran to its end. Begins the countdown to the next part
   * when parts remain; at the target the run is over and the switch goes off.
   */
  partCompleted: (part: { number: number; wanted: number }) => void;
  /** The countdown reached zero and the start is being attempted. */
  clearCountdown: () => void;
  /**
   * End the run of parts: no countdown, switch off. The next part needs a
   * button press again. `notify` tells the user when something other than
   * their own click ended it.
   */
  stop: (notify?: boolean) => void;
}

export const useAutoStartStore = create<AutoStartState>((set, get) => ({
  enabled: false,
  allowAdvisories: false,
  repeatOptions: null,
  delaySecs: 5,
  countdown: null,

  setEnabled: (enabled, allowAdvisories = false) => set({ enabled, allowAdvisories: enabled && allowAdvisories, countdown: null, repeatOptions: null }),

  setDelaySecs: (secs) => {
    if (!Number.isFinite(secs)) return;
    set({ delaySecs: Math.min(AUTO_START_MAX_SECS, Math.max(AUTO_START_MIN_SECS, Math.round(secs))) });
  },

  partCompleted: (part) => {
    const { enabled, delaySecs } = get();
    if (!enabled) return;
    if (part.wanted <= 0 || part.number >= part.wanted) {
      set({ enabled: false, allowAdvisories: false, countdown: null, repeatOptions: null });
      return;
    }
    set({
      countdown: { endsAt: Date.now() + delaySecs * 1000, number: part.number + 1, wanted: part.wanted },
    });
  },

  clearCountdown: () => set({ countdown: null }),

  stop: (notify = false) => {
    const { enabled, countdown } = get();
    if (!enabled && !countdown) return;
    set({ enabled: false, allowAdvisories: false, countdown: null, repeatOptions: null });
    if (notify) {
      useNotificationStore.getState().push(i18n.t('notifications.auto_start_stopped', { start: i18n.t('panels.machine.laser.start') }), 'warning', {
        // The operator may be at the laser, not the screen.
        autoDismissMs: null,
      });
    }
  },
}));
