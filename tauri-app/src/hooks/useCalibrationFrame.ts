import { useCallback, useEffect, useRef, useState } from 'react';
import i18n from '../i18n';
import { machineService } from '../services/machineService';
import { galvoFrameGuard, useMachineStore } from '../stores/machineStore';
import { useRemoteHostStore } from '../stores/remoteHostStore';
import type { JobProgress } from '../types/machine';

interface CalibrationFrame {
  valid: () => boolean;
  active: boolean;
  id?: string;
  pending?: Promise<JobProgress | null>;
  stopping?: Promise<void>;
}

/** Close and unmount also own a frame whose start or update is still in flight. */
export function useCalibrationFrame() {
  const frame = useRef<CalibrationFrame | null>(null);
  const [framing, setFraming] = useState(false);

  const stop = useCallback(async () => {
    const current = frame.current;
    if (!current) return;
    if (current.stopping) return current.stopping;
    setFraming(false);
    current.stopping = (async () => {
      // The start handler records the returned frame ID before this resumes.
      // A failed update can still leave an earlier preview active.
      await current.pending?.catch(() => undefined);
      if (!current.active || useRemoteHostStore.getState().enabled) return;
      const { finishFraming, emergencyStop } = useMachineStore.getState();
      if (current.id) {
        // Both JCZ operations target only our frame, even if another job
        // starts between IPCs. On cancellation failure disarm the next lap.
        try {
          await machineService.cancelJob(current.id);
        } catch {
          await finishFraming(current.id);
        }
      } else if (current.valid()) {
        // Static BSL frames have no job ID.
        await emergencyStop(i18n.t('panels.machine.laser.framing_stopped'));
      }
    })().finally(() => {
      if (frame.current === current) frame.current = null;
    });
    return current.stopping;
  }, []);

  const invalidate = useCallback(() => {
    const current = frame.current;
    if (!current || current.valid()) return;
    // A late JCZ reply still needs its ID-scoped cancellation. Detach the
    // old frame immediately so neither reply nor cleanup can own a restart.
    if (current.pending) void stop();
    frame.current = null;
    setFraming(false);
  }, [stop]);

  // Observe every transition, including disconnect/reconnect in one render.
  useEffect(() => useMachineStore.subscribe(invalidate), [invalidate]);

  const start = useCallback(async (send: () => Promise<JobProgress | null>) => {
    invalidate();
    // The wizard coalesces nudges. Do not replace an outstanding start
    // even if another caller submits one before React renders its busy state.
    if (frame.current?.pending || frame.current?.stopping) return;
    const current: CalibrationFrame = frame.current ?? { valid: galvoFrameGuard(), active: false };
    frame.current = current;
    try {
      current.pending = send();
      const progress = await current.pending;
      current.active = true;
      current.id = progress?.continuous_frame?.id ?? current.id;
      if (frame.current === current && !current.stopping && current.valid()) setFraming(true);
    } catch (error) {
      if (current.valid()) throw error;
    } finally {
      current.pending = undefined;
      if (!current.active && frame.current === current) frame.current = null;
    }
  }, [invalidate]);

  useEffect(() => () => { void stop(); }, [stop]);
  return { frame, framing, start, stop };
}
