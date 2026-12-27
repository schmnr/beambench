import { useEffect, useRef, useState } from 'react';
import { matchesRepeat, sessionJobOptions } from '../../types/jobOptions';
import { useUiStore } from '../../stores/uiStore';
import { useAutoStartStore } from '../../stores/autoStartStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import { serialRangeDone } from '../../utils/variableText';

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
export function useAutoStart(canStart: boolean, start: (valid: () => boolean) => Promise<boolean>): number | null {
  const countdown = useAutoStartStore((s) => s.countdown);
  const enabled = useAutoStartStore((s) => s.enabled);
  const stopCount = useMachineStore((s) => s.emergencyStopGeneration);
  const profileId = useMachineStore((s) => s.activeProfileId);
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
  }, [stopCount, projectId, profileId]);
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
    // Keep the countdown as a cancellation token through preview and preflight.
    // A new run, even with identical settings, cannot reuse it.
    const current = () => useAutoStartStore.getState().countdown === countdown;
    const cancel = () => {
      if (current()) useAutoStartStore.getState().stop(true);
    };
    let starting = false;
    const background = (window as Window & { __BEAMBENCH_BACKGROUND__?: boolean }).__BEAMBENCH_BACKGROUND__ === true;
    const obstructed = () => (!background && (!document.hasFocus() || document.hidden)) || !!document.querySelector(
      starting
        ? 'dialog[open], [aria-modal="true"]:not([aria-labelledby="preview-generation-title"]), [role="alertdialog"]'
        : 'dialog[open], [aria-modal="true"], [role="alertdialog"]',
    );
    const ready = () => {
      const machine = useMachineStore.getState();
      return machine.activeProfileId === profileId && machine.sessionState === 'ready'
        && machine.machineStatus?.run_state === 'idle' && machine.capabilities?.can_run_job
        && machine.bslFrame === null && machine.activeJobPurpose !== 'frame' && machine.emergencyStopGeneration === stopCount;
    };
    const sameOptions = () => {
      const expected = useAutoStartStore.getState().repeatOptions;
      return !expected || matchesRepeat(expected, sessionJobOptions(
        useUiStore.getState().jobOptions, useProjectStore.getState().selectedObjectIds,
      ));
    };
    const valid = () => current() && useAutoStartStore.getState().enabled && sameOptions()
      && !!ready() && !obstructed() && !aSerialIsDone();
    // Completion can arrive before the status poll catches up. Only this
    // initial running state can wait. Give the operator the entire delay
    // once idle, and never resume a countdown interrupted by an interlock.
    const finishing = () => {
      const machine = useMachineStore.getState();
      return machine.jobProgress?.state === 'completed' && machine.bslFrame === null && machine.activeJobPurpose !== 'frame'
        && machine.activeProfileId === profileId && machine.emergencyStopGeneration === stopCount
        && (machine.sessionState === 'running' || machine.sessionState === 'ready')
        && (machine.machineStatus?.run_state === 'run' || machine.machineStatus?.run_state === 'idle');
    };
    let waiting = !ready() && finishing();
    const deadline = Date.now() + 3000;
    const unsubscribe = useMachineStore.subscribe(() => {
      if (!ready() && !(waiting && finishing())) cancel();
    });
    const stopOnProjectChange = useProjectStore.subscribe((next, previous) => {
      if (next.project !== previous.project && starting) cancel();
    });
    const observer = new MutationObserver(() => { if (obstructed()) cancel(); });
    observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['open', 'aria-modal', 'role'] });
    if (!background) {
      window.addEventListener('blur', cancel);
      document.addEventListener('visibilitychange', cancel);
    }
    let lastShown: number | null = null;
    const tick = () => {
      // Cancelled or replaced since this timer was set up: do nothing.
      if (starting || !current()) return;
      if (waiting) {
        if (obstructed() || Date.now() > deadline) return cancel();
        const store = useAutoStartStore.getState();
        if (!ready() || !canStartRef.current) {
          setSecondsLeft(store.delaySecs);
          return;
        }
        waiting = false;
        store.partCompleted({ number: countdown.number - 1, wanted: countdown.wanted });
        return;
      }
      if (!valid() || !canStartRef.current) return cancel();
      const msLeft = countdown.endsAt - Date.now();
      const shown = Math.max(0, Math.ceil(msLeft / 1000));
      if (shown !== lastShown) {
        lastShown = shown;
        setSecondsLeft(shown);
        if (shown >= 1 && shown <= 3) beep();
      }
      if (msLeft > 0) return;
      // A suspended window must never fire a stale countdown on resume.
      if (msLeft < -1000) return cancel();
      starting = true;
      void startRef.current(valid).then((started) => {
        if (!started) cancel();
      }, cancel);
    };
    tick();
    const timer = window.setInterval(tick, TICK_MS);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('blur', cancel);
      document.removeEventListener('visibilitychange', cancel);
      observer.disconnect();
      unsubscribe();
      stopOnProjectChange();
    };
  }, [countdown, profileId, stopCount]);

  return countdown ? secondsLeft : null;
}
