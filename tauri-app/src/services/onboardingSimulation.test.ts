import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  createOnboardingSimulation,
  simulationController,
  type SimulationStep,
} from './onboardingSimulation';

const steps = [
  ['read_status', false],
  ['stop', true],
  ['wait_job', false],
  ['beam_off_job', true],
  ['low_power_mark', true],
] as const;
type Runner = ReturnType<typeof createOnboardingSimulation>;

function runStep(runner: Runner, step: SimulationStep) {
  expect(runner.getSnapshot()).toMatchObject({ phase: 'ready', step });
  runner.run();
  expect(runner.getSnapshot().phase).toBe('running');
  vi.runAllTimers();
  expect(runner.getSnapshot()).toMatchObject({ phase: 'question', status: 'Idle', step });
}

function reach(runner: Runner, target: SimulationStep) {
  for (const [step, answer] of steps) {
    if (step === target) return;
    runStep(runner, step);
    runner.answer(answer);
  }
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

it('maps only supported controller families', () => {
  for (const model of ['grbl', 'grbl_hal', 'fluid_nc'] as const) {
    expect(simulationController(model)).toBe('grbl');
  }
  expect(simulationController('marlin')).toBe('marlin');
  expect(simulationController('smoothieware')).toBe('smoothieware');
  for (const model of [null, undefined, 'unknown', 'jcz_lmc', 'snapmaker'] as const) {
    expect(simulationController(model)).toBeNull();
  }
});

describe.each(['grbl', 'marlin', 'smoothieware'] as const)('%s simulation', (controller) => {
  it('runs only the expected exchanges in order and records simulated results', () => {
    const runner = createOnboardingSimulation(controller);
    const grbl = controller === 'grbl';
    const smoothie = controller === 'smoothieware';
    const commands = (kind: SimulationStep) =>
      runner
        .getSnapshot()
        .transcript.filter(({ step }) => step === kind)
        .map(({ command }) => command);

    runStep(runner, 'read_status');
    expect(commands('read_status')).toEqual([grbl ? '?' : 'M115']);
    expect(runner.getSnapshot().transcript[0].response).toContain(
      grbl ? 'Idle' : smoothie ? 'Smoothieware' : 'Marlin',
    );
    runner.answer(false);

    runStep(runner, 'stop');
    expect(commands('stop')).toEqual(grbl ? ['Ctrl-X', '?'] : ['M112', 'SIM_RESET']);
    expect(runner.getSnapshot().transcript.slice(-1)[0]?.response).toContain('Idle');
    runner.answer(true);

    runStep(runner, 'wait_job');
    expect(commands('wait_job')).toEqual([grbl ? 'G4 P1' : smoothie ? 'G4 S1' : 'G4 P1000']);
    expect(runner.getSnapshot().strokes).toEqual([]);
    runner.answer(false);

    runStep(runner, 'beam_off_job');
    const square = ['X20 Y0', 'X20 Y20', 'X0 Y20', 'X0 Y0'];
    const off = smoothie ? 'M400' : 'M5';
    const done = grbl ? '?' : 'M400';
    expect(commands('beam_off_job')).toEqual([off, ...square.map((p) => 'G0 ' + p), done]);
    const outline = runner.getSnapshot().strokes;
    expect(outline.map((s) => s.to)).toEqual([
      [20, 0],
      [20, 20],
      [0, 20],
      [0, 0],
    ]);
    expect(outline.every((s) => !s.beam)).toBe(true);
    runner.answer(true);

    runStep(runner, 'low_power_mark');
    const on = smoothie ? [] : [grbl ? 'M4 S<low>' : 'M3 S<low>'];
    const line = (point: string) => 'G1 ' + point + (smoothie ? ' S<low>' : '');
    expect(commands('low_power_mark')).toEqual([
      off,
      ...on,
      ...square.map(line),
      off,
      'G0 X3 Y10',
      ...on,
      line('X3 Y17'),
      line('X8 Y17'),
      off,
      'G0 X3 Y14',
      ...on,
      line('X6 Y14'),
      off,
      'G0 X0 Y0',
      done,
    ]);
    expect(runner.getSnapshot().strokes.filter((s) => s.beam)).toEqual([
      ...outline.map((s) => ({ ...s, beam: true })),
      { from: [3, 10], to: [3, 17], beam: true },
      { from: [3, 17], to: [8, 17], beam: true },
      { from: [3, 14], to: [6, 14], beam: true },
    ]);
    runner.answer(true);

    const end = runner.getSnapshot();
    expect(end.phase).toBe('complete');
    expect(end.results).toEqual(
      steps.map(([step, answer]) => ({ step, answer, outcome: 'simulated_pass' })),
    );
    runner.run();
    runner.answer(false);
    expect(runner.getSnapshot()).toBe(end);
  });

  it.each(steps)('a wrong answer to %s ends the session', (step, pass) => {
    const runner = createOnboardingSimulation(controller);
    reach(runner, step);
    runStep(runner, step);
    runner.answer(!pass);
    const failed = runner.getSnapshot();
    expect(failed.phase).toBe('failed');
    expect(failed.results.slice(-1)[0]).toEqual({ step, answer: !pass, outcome: 'simulated_fail' });
    runner.run();
    runner.answer(pass);
    expect(runner.getSnapshot()).toBe(failed);
    expect(createOnboardingSimulation(controller).getSnapshot().step).toBe('read_status');
  });

  it.each(['wait_job', 'beam_off_job', 'low_power_mark'] as const)(
    'interrupts %s immediately',
    (step) => {
      const runner = createOnboardingSimulation(controller);
      reach(runner, step);
      runner.run();
      vi.advanceTimersByTime(450);
      const running = runner.getSnapshot();
      expect(running.status).toBe('Running');
      runner.stop();
      const stopped = runner.getSnapshot();
      expect(stopped).toMatchObject({ phase: 'stopped', status: 'Idle', step });
      expect(stopped.results.slice(-1)[0]).toEqual({ step, answer: null, outcome: 'stopped' });
      expect(stopped.transcript.slice(running.transcript.length).map((row) => row.command)).toEqual(
        controller === 'grbl' ? ['Ctrl-X', '?'] : ['M112', 'SIM_RESET'],
      );
      expect(stopped.position).toEqual(running.position);
      expect(stopped.strokes).toEqual(running.strokes);
      if (controller === 'grbl') {
        const [x, y] = stopped.position;
        expect(stopped.transcript.slice(-1)[0].response).toBe(`<Idle|MPos:${x},${y},0>`);
      }
      expect(vi.getTimerCount()).toBe(0);
      vi.runAllTimers();
      runner.run();
      runner.answer(true);
      runner.stop();
      expect(runner.getSnapshot()).toBe(stopped);
    },
  );
});

it('only accepts explicit answers after completion and ignores double starts and answers', () => {
  const runner = createOnboardingSimulation('grbl');
  const update = vi.fn();
  const unsubscribe = runner.subscribe(update);
  runner.answer(false);
  runner.run();
  runner.run();
  runner.answer(false);
  vi.runAllTimers();
  expect(update).toHaveBeenCalled();
  unsubscribe();
  update.mockClear();
  runner.answer(undefined as unknown as boolean);
  expect(runner.getSnapshot()).toMatchObject({
    phase: 'question',
    step: 'read_status',
    results: [],
  });
  expect(runner.getSnapshot().transcript).toHaveLength(1);
  runner.answer(false);
  runner.answer(true);
  expect(runner.getSnapshot()).toMatchObject({ phase: 'ready', step: 'stop' });
  expect(update).not.toHaveBeenCalled();
});
