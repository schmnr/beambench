import { useEffect, useRef, useState } from 'react';
import { useAutoStartStore } from '../../stores/autoStartStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import { serialRangeDone } from '../../utils/variableText';

/** How long a laser that is still finishing the last part is waited for at zero. */
const READY_GRACE_MS = 15_000;
const TICK_MS = 200;

/** A short tone on the last seconds, for an operator who is not watching the screen. */
function beep() {
  try {
    const AudioContextClass = window.AudioContext;
    if (!AudioContextClass) return;
    const context = new AudioContextClass();
    const tone = context.createOscillator();
    const volume = context.createGain();
    tone.frequency.value = 880;
    volume.gain.value = 0.15;
    tone.connect(volume);
    volume.connect(context.destination);
    tone.start();
    tone.stop(context.currentTime + 0.12);
    tone.onended = () => { void context.close(); };
  } catch {
    // No sound device: the countdown on screen still runs.
  }
}

/** A serial that this project steps has passed its last number. */
function aSerialIsDone(): boolean {
  return useProjectStore.getState().project?.objects.some((object) => (
    (object.data.type === 'text' || object.data.type === 'barcode')
    && object.data.variable_text
    && serialRangeDone(object.data.variable_text.source)
  )) ?? false;
}

/**
 * Runs the countdown to the next part of a counted run and starts it at zero
 * through the same Start the button uses. Lives with the Start button: when
 * the Laser panel is not on screen nothing can start by itself.
 *
 * Returns the seconds left while a countdown runs, else null.
 */
export function useAutoStart(canStart: boolean, start: () => Promise<boolean>): number | null {
  const countdown = useAutoStartStore((s) => s.countdown);
  const enabled = useAutoStartStore((s) => s.enabled);
  const stopCount = useMachineStore((s) => s.emergencyStopGeneration);
  const projectId = useProjectStore((s) => s.project?.metadata.project_id ?? null);
  const hasTarget = useProjectStore((s) => (s.project?.production?.parts_wanted ?? 0) > 0);
  const [secondsLeft, setSecondsLeft] = useState<number | null>(null);
  const canStartRef = useRef(canStart);
  const startRef = useRef(start);
  useEffect(() => {
    canStartRef.current = canStart;
    startRef.current = start;
  });

  // Emergency Stop, another project, or no target any more: the run is over.
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    useAutoStartStore.getState().stop();
  }, [stopCount, projectId]);
  useEffect(() => {
    if (enabled && !hasTarget) useAutoStartStore.getState().stop();
  }, [enabled, hasTarget]);

  // A countdown belongs to the panel that showed it from its first second.
  // One that began while no panel was on screen is dropped when a panel
  // appears, and one that is running is dropped when its panel goes away.
  useEffect(() => {
    const dropCountdown = () => {
      if (useAutoStartStore.getState().countdown) useAutoStartStore.getState().stop(true);
    };
    dropCountdown();
    return dropCountdown;
  }, []);

  useEffect(() => {
    if (!countdown) {
      setSecondsLeft(null);
      return;
    }
    let lastShown: number | null = null;
    const tick = () => {
      // Cancelled or replaced since this timer was set up: do nothing.
      if (useAutoStartStore.getState().countdown !== countdown) return;
      const msLeft = countdown.endsAt - Date.now();
      const shown = Math.max(0, Math.ceil(msLeft / 1000));
      if (shown !== lastShown) {
        lastShown = shown;
        setSecondsLeft(shown);
        if (shown >= 1 && shown <= 3) beep();
      }
      if (msLeft > 0) return;
      const store = useAutoStartStore.getState();
      if (aSerialIsDone()) {
        store.stop(true);
        return;
      }
      // The laser may still be finishing the last part. Wait a little,
      // then give the next part back to the operator. Never start long
      // after the countdown the operator saw.
      if (msLeft < -READY_GRACE_MS) {
        store.stop(true);
        return;
      }
      if (!canStartRef.current) return;
      store.clearCountdown();
      void startRef.current().then((started) => {
        if (!started) useAutoStartStore.getState().stop(true);
      });
    };
    tick();
    const timer = window.setInterval(tick, TICK_MS);
    return () => window.clearInterval(timer);
  }, [countdown]);

  return countdown ? secondsLeft : null;
}
