import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useJobRecoveryStore } from '../jobRecoveryStore';
import { useNotificationStore } from '../notificationStore';
import { useMachineStore } from '../machineStore';
import { jobRecoveryService } from '../../services/jobRecoveryService';
import type { JobContinuePlan, JobRecoverySummary } from '../../types/jobRecovery';
import type { MachineRunState, MachineStatus } from '../../types/machine';

vi.mock('../../services/jobRecoveryService', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../services/jobRecoveryService')>();
  return {
    ...actual,
    jobRecoveryService: {
      get: vi.fn(),
      discard: vi.fn().mockResolvedValue(undefined),
      check: vi.fn(),
      start: vi.fn().mockResolvedValue(undefined),
      frame: vi.fn().mockResolvedValue({ state: 'running' }),
    },
  };
});

const SUMMARY: JobRecoverySummary = {
  job_id: 'j1',
  project_name: 'Sign',
  percent_done: 40,
  stopped_at: '2026-12-11T10:00:00Z',
  blocker: null,
};

const PLAN = {
  preview: {},
  restart_points: [
    { line: 10, sequence: 1, fraction: 0.2 },
    { line: 20, sequence: 2, fraction: 0.4 },
    { line: 30, sequence: 3, fraction: 0.6 },
  ],
  suggested: 1,
} as unknown as JobContinuePlan;

const STATUS: MachineStatus = {
  run_state: 'idle',
  machine_position: { x: 0, y: 0, z: 0 },
  work_position: { x: 0, y: 0, z: 0 },
  feed_rate: 0,
  spindle_speed: 0,
  feed_override: 100,
  spindle_override: 100,
  rapid_override: 100,
  pin_states: '',
};

/** What polling shows: the controller's run state, and the session state the machine store derives from it. */
function report(runState: MachineRunState) {
  const sessionState = runState === 'alarm'
    ? 'alarm'
    : useMachineStore.getState().sessionState === 'alarm' && runState === 'idle'
      ? 'ready'
      : useMachineStore.getState().sessionState;
  useMachineStore.setState({ machineStatus: { ...STATUS, run_state: runState }, sessionState });
}

/** Locked in alarm, as after Stop, Cancel mid-motion or a controller reset. */
function machineInAlarm() {
  useMachineStore.setState({ sessionState: 'alarm', machineStatus: { ...STATUS, run_state: 'alarm' } });
}

/** `home()` as the machine store runs it: status refreshes while the controller starts homing. */
function homeThatStartsHoming() {
  return vi.fn(async () => {
    report('alarm');
    report('home');
  });
}

/** The controller reports idle and the backend reports `machine.homed`. */
function finishHoming() {
  report('idle');
  useJobRecoveryStore.getState().notifyHomed();
}

const initialRecovery = useJobRecoveryStore.getState();
const initialMachine = useMachineStore.getState();
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  useMachineStore.setState({ home: vi.fn().mockResolvedValue(undefined), error: null });
});

afterEach(() => {
  vi.clearAllMocks();
  useJobRecoveryStore.setState(initialRecovery, true);
  useMachineStore.setState(initialMachine, true);
});

describe('jobRecoveryStore', () => {
  it('refresh_loads_summary', async () => {
    vi.mocked(jobRecoveryService.get).mockResolvedValue(SUMMARY);
    await useJobRecoveryStore.getState().refresh();
    expect(useJobRecoveryStore.getState().summary).toEqual(SUMMARY);
  });

  it('beginContinue_homes_then_checks', async () => {
    vi.mocked(jobRecoveryService.check).mockResolvedValue(PLAN);
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const run = useJobRecoveryStore.getState().beginContinue();
    await flush();
    expect(useMachineStore.getState().home).toHaveBeenCalledTimes(1);
    expect(useJobRecoveryStore.getState().phase).toBe('homing');
    expect(jobRecoveryService.check).not.toHaveBeenCalled();
    useJobRecoveryStore.getState().notifyHomed();
    await run;
    expect(jobRecoveryService.check).toHaveBeenCalledTimes(1);
    const state = useJobRecoveryStore.getState();
    expect(state.phase).toBe('choosing');
    expect(state.selected).toBe(1);
    expect(state.plan).toEqual(PLAN);
  });

  it('beginContinue_shows_blocker_from_error_details', async () => {
    vi.mocked(jobRecoveryService.check).mockRejectedValue({
      details: { blocker: 'position_mismatch' },
    });
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const run = useJobRecoveryStore.getState().beginContinue();
    await flush();
    useJobRecoveryStore.getState().notifyHomed();
    await run;
    const state = useJobRecoveryStore.getState();
    expect(state.error).toBe('position_mismatch');
    expect(state.phase).toBe('idle');
    expect(state.summary).toEqual(SUMMARY);
  });

  it('beginContinue_nothing_left_clears_summary', async () => {
    vi.mocked(jobRecoveryService.check).mockRejectedValue({
      details: { nothing_left: true },
    });
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const run = useJobRecoveryStore.getState().beginContinue();
    await flush();
    useJobRecoveryStore.getState().notifyHomed();
    await run;
    const state = useJobRecoveryStore.getState();
    expect(state.error).toBe('nothing_left');
    expect(state.summary).toBeNull();
  });

  it('beginContinue_gives_up_quietly_when_the_laser_disconnects', async () => {
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const run = useJobRecoveryStore.getState().beginContinue();
    await flush();
    useJobRecoveryStore.getState().notifyHomeAborted();
    await run;
    expect(jobRecoveryService.check).not.toHaveBeenCalled();
    expect(useJobRecoveryStore.getState().phase).toBe('idle');
    expect(useJobRecoveryStore.getState().error).toBeNull();
  });

  it('startHere_rehomes_when_position_lost', async () => {
    vi.mocked(jobRecoveryService.check).mockResolvedValue(PLAN);
    vi.mocked(jobRecoveryService.start).mockRejectedValueOnce({ details: { needs_home: true } });
    useJobRecoveryStore.setState({
      summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 2,
    });
    const run = useJobRecoveryStore.getState().startHere();
    await flush();
    expect(jobRecoveryService.start).toHaveBeenCalledWith(30);
    expect(useMachineStore.getState().home).toHaveBeenCalledTimes(1);
    useJobRecoveryStore.getState().notifyHomed();
    await run;
    const state = useJobRecoveryStore.getState();
    expect(state.phase).toBe('choosing');
    expect(state.selected).toBe(2);
  });

  it('startHere_clears_the_note_about_the_earlier_stop', async () => {
    vi.mocked(jobRecoveryService.start).mockResolvedValueOnce(undefined as never);
    useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 2 });
    useMachineStore.setState({ lastJobFailure: 'boom' });
    await useJobRecoveryStore.getState().startHere();
    expect(useJobRecoveryStore.getState().summary).toBeNull();
    expect(useMachineStore.getState().lastJobFailure).toBeNull();
  });

  it('discard_clears_summary', async () => {
    useJobRecoveryStore.setState({ summary: SUMMARY, error: 'position_mismatch' });
    useMachineStore.setState({ lastJobFailure: 'boom' });
    await useJobRecoveryStore.getState().discard();
    expect(jobRecoveryService.discard).toHaveBeenCalled();
    expect(useJobRecoveryStore.getState().summary).toBeNull();
    expect(useJobRecoveryStore.getState().error).toBeNull();
    expect(useMachineStore.getState().lastJobFailure).toBeNull();
  });

  it('a_new_jobs_summary_clears_the_old_error', async () => {
    useJobRecoveryStore.setState({ summary: SUMMARY, error: 'position_mismatch' });
    vi.mocked(jobRecoveryService.get).mockResolvedValue({ ...SUMMARY, job_id: 'j2' });
    await useJobRecoveryStore.getState().refresh();
    const state = useJobRecoveryStore.getState();
    expect(state.summary?.job_id).toBe('j2');
    expect(state.error).toBeNull();
  });

  it('a_check_that_resolves_after_discard_is_dropped', async () => {
    let resolveCheck: (plan: JobContinuePlan) => void = () => {};
    vi.mocked(jobRecoveryService.check).mockReturnValue(
      new Promise<JobContinuePlan>((resolve) => { resolveCheck = resolve; }),
    );
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const run = useJobRecoveryStore.getState().beginContinue();
    await flush();
    useJobRecoveryStore.getState().notifyHomed();
    await flush();
    await useJobRecoveryStore.getState().discard();
    resolveCheck(PLAN);
    await run;
    const state = useJobRecoveryStore.getState();
    expect(state.phase).toBe('idle');
    expect(state.plan).toBeNull();
    expect(state.summary).toBeNull();
  });

  it('a_second_beginContinue_is_ignored_while_one_runs', async () => {
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const first = useJobRecoveryStore.getState().beginContinue();
    await flush();
    await useJobRecoveryStore.getState().beginContinue();
    expect(useMachineStore.getState().home).toHaveBeenCalledTimes(1);
    useJobRecoveryStore.getState().notifyHomeAborted();
    await first;
  });

  it('an_unexpected_check_failure_surfaces_a_message', async () => {
    vi.mocked(jobRecoveryService.check).mockRejectedValue(new Error('Laser is busy'));
    useNotificationStore.setState({ notifications: [] });
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const run = useJobRecoveryStore.getState().beginContinue();
    await flush();
    useJobRecoveryStore.getState().notifyHomed();
    await run;
    expect(useJobRecoveryStore.getState().phase).toBe('idle');
    const messages = useNotificationStore.getState().notifications;
    expect(messages.length).toBe(1);
    expect(messages[0].type).toBe('error');
    expect(messages[0].message).toContain('Laser is busy');
  });
  it('frameRemaining_calls_service', async () => {
    useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 2 });
    await useJobRecoveryStore.getState().frameRemaining();
    expect(jobRecoveryService.frame).toHaveBeenCalledWith(30);
    expect(jobRecoveryService.start).not.toHaveBeenCalled();
    const state = useJobRecoveryStore.getState();
    expect(state.phase).toBe('choosing');
    expect(state.plan).toEqual(PLAN);
    expect(state.summary).toEqual(SUMMARY);
  });

  it('frameRemaining_rehomes_when_the_laser_needs_homing', async () => {
    vi.mocked(jobRecoveryService.frame).mockRejectedValueOnce({ details: { needs_home: true } });
    vi.mocked(jobRecoveryService.check).mockResolvedValue(PLAN);
    useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 2 });
    const run = useJobRecoveryStore.getState().frameRemaining();
    await flush();
    expect(useMachineStore.getState().home).toHaveBeenCalledTimes(1);
    expect(useJobRecoveryStore.getState().phase).toBe('homing');
    useJobRecoveryStore.getState().notifyHomed();
    await run;
    const state = useJobRecoveryStore.getState();
    expect(state.phase).toBe('choosing');
    expect(state.selected).toBe(2);
  });

  it('frameRemaining_reports_an_unexpected_failure_and_keeps_choosing', async () => {
    vi.mocked(jobRecoveryService.frame).mockRejectedValueOnce(new Error('A job is already active.'));
    useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 0 });
    await useJobRecoveryStore.getState().frameRemaining();
    expect(useJobRecoveryStore.getState().phase).toBe('choosing');
    expect(useNotificationStore.getState().notifications.some((n) => n.type === 'error')).toBe(true);
  });

  it('frameRemaining_drops_a_result_after_cancel', async () => {
    let finish: (value: unknown) => void = () => {};
    vi.mocked(jobRecoveryService.frame).mockReturnValueOnce(
      new Promise((resolve) => { finish = resolve; }) as never,
    );
    useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 0 });
    const run = useJobRecoveryStore.getState().frameRemaining();
    useJobRecoveryStore.getState().cancelChoosing();
    finish({ state: 'running' });
    await run;
    expect(useJobRecoveryStore.getState().phase).toBe('idle');
  });
  describe('homing from alarm', () => {
    beforeEach(() => {
      machineInAlarm();
      useMachineStore.setState({ home: homeThatStartsHoming() });
      vi.mocked(jobRecoveryService.check).mockResolvedValue(PLAN);
    });

    it('beginContinue_from_alarm_homes_once_then_checks', async () => {
      useJobRecoveryStore.setState({ summary: SUMMARY });
      const run = useJobRecoveryStore.getState().beginContinue();
      await flush();
      expect(useJobRecoveryStore.getState().phase).toBe('homing');
      finishHoming();
      await run;
      expect(useMachineStore.getState().home).toHaveBeenCalledTimes(1);
      expect(jobRecoveryService.check).toHaveBeenCalledTimes(1);
      expect(useJobRecoveryStore.getState().phase).toBe('choosing');
    });

    it('beginContinue_gives_up_on_a_new_alarm_during_homing', async () => {
      useJobRecoveryStore.setState({ summary: SUMMARY });
      const run = useJobRecoveryStore.getState().beginContinue();
      await flush();
      // Homing failed: the controller went from homing back into alarm.
      report('alarm');
      await run;
      useJobRecoveryStore.getState().notifyHomed();
      await flush();
      expect(jobRecoveryService.check).not.toHaveBeenCalled();
      expect(useJobRecoveryStore.getState().phase).toBe('idle');
    });

    it('beginContinue_gives_up_when_the_laser_disconnects_during_homing', async () => {
      useJobRecoveryStore.setState({ summary: SUMMARY });
      const run = useJobRecoveryStore.getState().beginContinue();
      await flush();
      useMachineStore.setState({ sessionState: 'disconnected', machineStatus: null });
      await run;
      expect(jobRecoveryService.check).not.toHaveBeenCalled();
      expect(useJobRecoveryStore.getState().phase).toBe('idle');
    });

    it('beginContinue_gives_up_after_the_homing_timeout', async () => {
      vi.useFakeTimers();
      try {
        useJobRecoveryStore.setState({ summary: SUMMARY });
        const run = useJobRecoveryStore.getState().beginContinue();
        await vi.advanceTimersByTimeAsync(119_000);
        expect(useJobRecoveryStore.getState().phase).toBe('homing');
        await vi.advanceTimersByTimeAsync(1_000);
        await run;
        expect(jobRecoveryService.check).not.toHaveBeenCalled();
        expect(useJobRecoveryStore.getState().phase).toBe('idle');
      } finally {
        vi.useRealTimers();
      }
    });

    for (const action of ['startHere', 'frameRemaining'] as const) {
      const refuseNeedingHome = () => {
        const refusal = { details: { needs_home: true } };
        if (action === 'startHere') {
          vi.mocked(jobRecoveryService.start).mockRejectedValueOnce(refusal);
        } else {
          vi.mocked(jobRecoveryService.frame).mockRejectedValueOnce(refusal);
        }
      };

      it(`${action}_rehomes_from_alarm_once_then_checks`, async () => {
        refuseNeedingHome();
        useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 2 });
        const run = useJobRecoveryStore.getState()[action]();
        await flush();
        expect(useJobRecoveryStore.getState().phase).toBe('homing');
        finishHoming();
        await run;
        expect(useMachineStore.getState().home).toHaveBeenCalledTimes(1);
        expect(jobRecoveryService.check).toHaveBeenCalledTimes(1);
        const state = useJobRecoveryStore.getState();
        expect(state.phase).toBe('choosing');
        expect(state.selected).toBe(2);
      });

      it(`${action}_rehome_gives_up_on_a_new_alarm`, async () => {
        refuseNeedingHome();
        useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 2 });
        const run = useJobRecoveryStore.getState()[action]();
        await flush();
        report('alarm');
        await run;
        expect(jobRecoveryService.check).not.toHaveBeenCalled();
        expect(useJobRecoveryStore.getState().phase).toBe('idle');
      });

      it(`${action}_rehome_gives_up_after_the_homing_timeout`, async () => {
        vi.useFakeTimers();
        try {
          refuseNeedingHome();
          useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 2 });
          const run = useJobRecoveryStore.getState()[action]();
          await vi.advanceTimersByTimeAsync(119_000);
          expect(useJobRecoveryStore.getState().phase).toBe('homing');
          await vi.advanceTimersByTimeAsync(1_000);
          await run;
          expect(jobRecoveryService.check).not.toHaveBeenCalled();
          expect(useJobRecoveryStore.getState().phase).toBe('idle');
        } finally {
          vi.useRealTimers();
        }
      });
    }
  });

  describe('a refusal can be tried again', () => {
    it('a_check_refusal_keeps_continue_and_pressing_it_again_clears_the_line', async () => {
      vi.mocked(jobRecoveryService.check)
        .mockRejectedValueOnce({ details: { blocker: 'position_mismatch' } })
        .mockResolvedValueOnce(PLAN);
      useJobRecoveryStore.setState({ summary: SUMMARY });
      const first = useJobRecoveryStore.getState().beginContinue();
      await flush();
      useJobRecoveryStore.getState().notifyHomed();
      await first;
      expect(useJobRecoveryStore.getState().error).toBe('position_mismatch');
      expect(useJobRecoveryStore.getState().summary?.blocker).toBeNull();

      const second = useJobRecoveryStore.getState().beginContinue();
      await flush();
      expect(useJobRecoveryStore.getState().error).toBeNull();
      expect(useJobRecoveryStore.getState().phase).toBe('homing');
      useJobRecoveryStore.getState().notifyHomed();
      await second;
      expect(useMachineStore.getState().home).toHaveBeenCalledTimes(2);
      expect(useJobRecoveryStore.getState().phase).toBe('choosing');
    });

    it('a_start_refusal_shows_its_line_and_allows_continue_again', async () => {
      vi.mocked(jobRecoveryService.start).mockRejectedValueOnce({ details: { blocker: 'offset_changed' } });
      useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 1 });
      await useJobRecoveryStore.getState().startHere();
      const state = useJobRecoveryStore.getState();
      expect(state.error).toBe('offset_changed');
      expect(state.phase).toBe('idle');
      expect(state.summary).toEqual(SUMMARY);
    });

    it('a_frame_refusal_shows_its_line_and_allows_continue_again', async () => {
      vi.mocked(jobRecoveryService.frame).mockRejectedValueOnce({ details: { blocker: 'settings_changed' } });
      useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 1 });
      await useJobRecoveryStore.getState().frameRemaining();
      const state = useJobRecoveryStore.getState();
      expect(state.error).toBe('settings_changed');
      expect(state.phase).toBe('idle');
      expect(state.summary).toEqual(SUMMARY);
    });
  });

  it('a_failed_discard_while_homing_returns_to_idle', async () => {
    vi.mocked(jobRecoveryService.discard).mockRejectedValueOnce(new Error('disk full'));
    vi.mocked(jobRecoveryService.get).mockResolvedValue(SUMMARY);
    useJobRecoveryStore.setState({ summary: SUMMARY });
    const run = useJobRecoveryStore.getState().beginContinue();
    await flush();
    expect(useJobRecoveryStore.getState().phase).toBe('homing');

    await useJobRecoveryStore.getState().discard();
    await run;

    const state = useJobRecoveryStore.getState();
    expect(state.phase).toBe('idle');
    expect(state.plan).toBeNull();
    expect(state.summary).toEqual(SUMMARY);
  });

  it('a_failed_discard_while_choosing_returns_to_idle', async () => {
    vi.mocked(jobRecoveryService.discard).mockRejectedValueOnce(new Error('disk full'));
    vi.mocked(jobRecoveryService.get).mockResolvedValue(SUMMARY);
    useJobRecoveryStore.setState({ summary: SUMMARY, phase: 'choosing', plan: PLAN, selected: 1 });

    await useJobRecoveryStore.getState().discard();

    const state = useJobRecoveryStore.getState();
    expect(state.phase).toBe('idle');
    expect(state.plan).toBeNull();
  });
});
