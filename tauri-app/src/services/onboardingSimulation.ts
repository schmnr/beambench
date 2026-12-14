import type { ControllerModel } from '../types/machine';

export type SimulationController = 'grbl' | 'marlin' | 'smoothieware';

export function simulationController(
  model: ControllerModel | null | undefined,
): SimulationController | null {
  switch (model) {
    case 'grbl':
    case 'grbl_hal':
    case 'fluid_nc':
      return 'grbl';
    case 'marlin':
    case 'smoothieware':
      return model;
    default:
      return null;
  }
}

// The session owns the order and question polarity. A new session starts from scratch.
const steps = [
  { kind: 'read_status', pass: false },
  { kind: 'stop', pass: true },
  { kind: 'wait_job', pass: false },
  { kind: 'beam_off_job', pass: true },
  { kind: 'low_power_mark', pass: true },
] as const;
export type SimulationStep = (typeof steps)[number]['kind'];

type Point = readonly [number, number];
type Stroke = { from: Point; to: Point; beam: boolean };
type Exchange = { command: string; response: string };
type Result = {
  step: SimulationStep;
  answer: boolean | null;
  outcome: 'simulated_pass' | 'simulated_fail' | 'stopped';
};

export interface SimulationState {
  readonly controller: SimulationController;
  readonly phase: 'ready' | 'running' | 'question' | 'failed' | 'stopped' | 'complete';
  readonly step: SimulationStep;
  readonly status: 'Idle' | 'Running' | 'Recovery';
  readonly position: Point;
  readonly strokes: readonly Stroke[];
  readonly transcript: readonly (Exchange & { step: SimulationStep })[];
  readonly results: readonly Result[];
}

const origin: Point = [0, 0];

function idle([x, y]: Point = origin): Exchange {
  return { command: '?', response: `<Idle|MPos:${x},${y},0>` };
}

function halt(controller: SimulationController, position: Point = origin): Exchange[] {
  // M112 requires recovery. Only the virtual controller resets automatically.
  return controller === 'grbl'
    ? [{ command: 'Ctrl-X', response: 'Grbl' }, idle(position)]
    : [
        { command: 'M112', response: 'HALT' },
        { command: 'SIM_RESET', response: 'Idle' },
      ];
}

type Frame = Exchange & { delay: number; to?: Point; beam?: boolean };
const square: Point[] = [[20, 0], [20, 20], [0, 20], origin];

// Display-only exchanges. Power is symbolic, independent of machine settings.
// Coordinates in mm, Y up. The F uses two strokes with the beam off between them.
function motion(controller: SimulationController, mark: boolean): Frame[] {
  const smoothie = controller === 'smoothieware';
  const off = smoothie ? 'M400' : 'M5';
  const frames: Frame[] = [];
  const command = (command: string) => frames.push({ command, response: 'ok', delay: 60 });
  function move(to: Point, beam: boolean) {
    const [x, y] = to;
    frames.push({
      command: `${beam ? 'G1' : 'G0'} X${x} Y${y}${beam && smoothie ? ' S<low>' : ''}`,
      response: 'ok',
      delay: mark ? 150 : 250,
      to,
      beam,
    });
  }
  function draw(points: Point[]) {
    if (!smoothie) command(controller === 'grbl' ? 'M4 S<low>' : 'M3 S<low>');
    for (const point of points) move(point, true);
    command(off);
  }

  command(off);
  if (mark) {
    draw(square);
    move([3, 10], false);
    draw([
      [3, 17],
      [8, 17],
    ]);
    move([3, 14], false);
    draw([[6, 14]]);
    move(origin, false);
  } else {
    for (const point of square) move(point, false);
  }
  if (controller === 'grbl') frames.push({ ...idle(), delay: 60 });
  else command('M400');
  return frames;
}

function script(controller: SimulationController, step: SimulationStep): Frame[] {
  switch (step) {
    case 'read_status': {
      const firmware = controller === 'marlin' ? 'Marlin' : 'Smoothieware';
      return controller === 'grbl'
        ? [{ ...idle(), delay: 400 }]
        : [{ command: 'M115', response: `FIRMWARE_NAME:${firmware} · ok`, delay: 400 }];
    }
    case 'stop':
      return halt(controller).map((exchange) => ({ ...exchange, delay: 200 }));
    case 'wait_job': {
      const dwell = { grbl: 'G4 P1', marlin: 'G4 P1000', smoothieware: 'G4 S1' };
      return [{ command: dwell[controller], response: 'ok', delay: 1000 }];
    }
    case 'beam_off_job':
    case 'low_power_mark':
      return motion(controller, step === 'low_power_mark');
  }
}

/** A disposable, local-only rehearsal. No device, project, transport or report handles. */
export function createOnboardingSimulation(controller: SimulationController) {
  let state: SimulationState = {
    controller,
    phase: 'ready',
    step: steps[0].kind,
    status: 'Idle',
    position: origin,
    strokes: [],
    transcript: [],
    results: [],
  };
  let timer: ReturnType<typeof setTimeout> | undefined;
  const listeners = new Set<() => void>();

  function update(change: Partial<SimulationState>) {
    state = { ...state, ...change };
    listeners.forEach((listener) => listener());
  }

  function run() {
    if (state.phase !== 'ready') return;
    const { step } = state;
    const frames = script(controller, step);
    function schedule(index: number) {
      const { command, response, delay, to, beam } = frames[index];
      timer = setTimeout(() => {
        if (state.phase !== 'running') return;
        const done = index + 1 === frames.length;
        if (!done) schedule(index + 1);
        update({
          phase: done ? 'question' : 'running',
          status: done ? 'Idle' : state.status,
          transcript: [...state.transcript, { step, command, response }],
          position: to ?? state.position,
          strokes: to
            ? [...state.strokes, { from: state.position, to, beam: !!beam }]
            : state.strokes,
        });
      }, delay);
    }
    schedule(0);
    update({
      phase: 'running',
      status: step === 'stop' ? 'Recovery' : step === 'read_status' ? 'Idle' : 'Running',
      position: origin,
      strokes: [],
    });
  }

  function stop() {
    if (state.phase !== 'running') return;
    clearTimeout(timer);
    const { step } = state;
    update({
      phase: 'stopped',
      status: 'Idle',
      transcript: [
        ...state.transcript,
        ...halt(controller, state.position).map((exchange) => ({ step, ...exchange })),
      ],
      results: [...state.results, { step, answer: null, outcome: 'stopped' }],
    });
  }

  function answer(answer: boolean) {
    if (state.phase !== 'question' || typeof answer !== 'boolean') return;
    const { step, results } = state;
    const passed = answer === steps[results.length].pass;
    const next = steps[results.length + 1];
    update({
      phase: !passed ? 'failed' : next ? 'ready' : 'complete',
      step: passed && next ? next.kind : step,
      results: [
        ...results,
        { step, answer, outcome: passed ? 'simulated_pass' : 'simulated_fail' },
      ],
      ...(passed && next && { strokes: [], position: origin }),
    });
  }

  return {
    getSnapshot: () => state,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    run,
    stop,
    answer,
  };
}
