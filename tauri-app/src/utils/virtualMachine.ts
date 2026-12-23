// Deterministic desktop simulation. No machine store, transport or clock access.
// The UI and the automated fault checks step through the same compiled motions.
import type { MatrixRow, Motion, UnsupportedReason, VirtualTarget } from '../services/virtualMachineService';

/** The desktop and headless runner must count every cell in exactly one group. */
export function matrixOutcome(row: MatrixRow) {
  if (row.status !== 'passed') return row.status;
  if (row.scope === 'standard') return 'standard_passed';
  if (row.scope === 'synthetic_accessory') return 'synthetic_passed';
  // A stale or incomplete reply cannot establish what was tested.
  return 'untested';
}

export function matrixReason(row: MatrixRow): UnsupportedReason {
  return row.reason ?? 'unverified';
}

export function summarizeMatrix(rows: readonly MatrixRow[]) {
  const by_reason: Record<UnsupportedReason, number> = {
    hardware_limit: 0, driver_unsupported: 0, simulator_gap: 0, unverified: 0, mode_restriction: 0,
  };
  const summary = {
    checks: rows.length, standard_passed: 0, synthetic_passed: 0,
    failed: 0, unsupported: 0, untested: 0, by_reason,
  };
  for (const row of rows) {
    summary[matrixOutcome(row)]++;
    if (row.status === 'unsupported') by_reason[matrixReason(row)]++;
  }
  return summary;
}

export const FAULTS = ['usb', 'network', 'lost_ack', 'reset', 'door', 'stuck_stop', 'corrupt', 'laser_off', 'shutdown'] as const;
export type Fault = typeof FAULTS[number];
type Position = Pick<Motion, 'x' | 'y' | 'z' | 'a'>;
type Phase = 'idle' | 'running' | 'paused' | 'cancelled' | 'completed' | 'stopped' | 'failed';
export type ScheduledFault = { fault: Fault; step: number };

export interface Simulation {
  target: VirtualTarget;
  trace: readonly Motion[];
  route: readonly Motion[];
  connected: boolean;
  phase: Phase;
  framing: boolean;
  position: Position;
  origin: Position;
  index: number;
  inMotionMs: number;
  elapsedMs: number;
  feed: number;
  powerCap: number;
  armed: boolean;
  fault: Fault | null;
  scheduled: ScheduledFault | null;
  unconfirmed: boolean;
}

export type Action =
  | { type: 'connect' | 'disconnect' | 'home' | 'origin' | 'clearOrigin' | 'frame' | 'arm' | 'pedal' |
      'start' | 'pause' | 'resume' | 'cancel' | 'stop' | 'reset' }
  | { type: 'jog'; axis: keyof Position; delta: number }
  | { type: 'feed' | 'powerCap' | 'tick'; value: number }
  | { type: 'inject'; fault: Fault }
  | { type: 'schedule'; at: ScheduledFault | null };

const zero = { x: 0, y: 0, z: 0, a: 0 };

export function simulation(target: VirtualTarget, trace: readonly Motion[]): Simulation {
  return {
    target, trace, route: trace, connected: target.kind === 'export', phase: 'idle', framing: false,
    position: zero, origin: zero, index: 0, inMotionMs: 0, elapsedMs: 0, feed: 100, powerCap: 100,
    armed: false, fault: null, scheduled: null, unconfirmed: false,
  };
}

export function busy(s: Simulation) {
  return s.phase === 'running' || s.phase === 'paused';
}

export function power(s: Simulation) {
  if (s.unconfirmed) return null;
  return s.phase === 'running' ? Math.min(s.powerCap, s.route[s.index]?.power ?? 0) : 0;
}

export function bounds(trace: readonly Motion[]) {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const m of trace) {
    x0 = Math.min(x0, m.x);
    y0 = Math.min(y0, m.y);
    x1 = Math.max(x1, m.x);
    y1 = Math.max(y1, m.y);
  }
  return { x0, y0, x1, y1 };
}

export function fits(target: VirtualTarget, origin: Position, box: ReturnType<typeof bounds>) {
  return box.x0 + origin.x >= 0 && box.y0 + origin.y >= 0 &&
    box.x1 + origin.x <= target.width && box.y1 + origin.y <= target.height;
}

export function virtualControls(target: VirtualTarget) {
  const exportOnly = target.kind === 'export';
  const aliencell = target.driver.startsWith('aliencell');
  const gantry = ['grbl', 'grbl_hal', 'generic_grbl', 'fluid_nc', 'marlin', 'snapmaker', 'smoothieware', 'ruida', 'lihuiyu'].includes(target.driver);
  const jog = !exportOnly && !target.galvo && gantry;
  const p2 = target.driver === 'xtool_v2' && /p2s?$/i.test(target.model || target.id);
  return {
    exportOnly, aliencell, jog,
    home: jog && target.driver !== 'generic_grbl',
    frame: !target.status_only && !exportOnly && !p2 && target.driver !== 'xtool_m1',
    pedal: !target.status_only && !exportOnly && /^(jcz|bsl)/.test(target.driver),
  };
}

// Include starts and ends of burns, excluding unpowered approach and park.
export function frameBounds(trace: readonly Motion[]) {
  const marking = trace.filter((m, i) => m.power > 0 || trace[i + 1]?.power > 0);
  const box = bounds(marking.length ? marking : trace);
  // A trace with no lead-in begins its first burn at machine zero.
  if (trace[0]?.power > 0) {
    box.x0 = Math.min(0, box.x0);
    box.x1 = Math.max(0, box.x1);
    box.y0 = Math.min(0, box.y0);
    box.y1 = Math.max(0, box.y1);
  }
  return box;
}

function frameRoute(s: Simulation): Motion[] {
  const { x0, y0, x1, y1 } = frameBounds(s.trace);
  let from = s.position;
  return [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]].map(([x, y]) => {
    const next = { x: x + s.origin.x, y: y + s.origin.y, z: from.z, a: from.a };
    const ms = Math.hypot(next.x - from.x, next.y - from.y) * 10;
    from = next;
    return { ...next, power: 0, ms, command: 'FRAME' };
  });
}

// A frame is a temporary, unpowered route. Restore job inspection when it ends.
function endFrame(s: Simulation): Simulation {
  return s.framing ? { ...s, framing: false, route: s.trace, index: 0, inMotionMs: 0 } : s;
}

function inject(s: Simulation, fault: Fault): Simulation {
  const linkLost = fault === 'usb' || fault === 'network' || fault === 'shutdown' || fault === 'reset';
  // Opening the interlock and a latched stop cut simulated output. A lost
  // connection or invalid reply during emission cannot confirm that it ceased.
  const interlocked = fault === 'door' || fault === 'stuck_stop';
  const unconfirmed = fault === 'laser_off' || (!interlocked && (power(s) ?? 0) > 0);
  return {
    ...endFrame(s), fault, unconfirmed, phase: 'failed', armed: false, scheduled: null,
    connected: !linkLost,
  };
}

function advance(state: Simulation, budget: number): Simulation {
  if (state.phase !== 'running' || !Number.isFinite(budget) || budget <= 0) return state;
  const s = { ...state };
  while (s.index < s.route.length) {
    if (!s.framing && s.scheduled?.step === s.index + 1) return inject(s, s.scheduled.fault);
    if (budget <= 0) break;
    const move = s.route[s.index];
    const from = s.position;
    const end = {
      x: move.x + (s.framing ? 0 : s.origin.x),
      y: move.y + (s.framing ? 0 : s.origin.y),
      z: move.z, a: move.a,
    };
    const stationary = end.x === from.x && end.y === from.y && end.z === from.z && end.a === from.a;
    const rate = stationary ? 1 : s.feed / 100;
    const remaining = Math.max(0, move.ms - s.inMotionMs);
    const used = Math.min(budget, remaining / rate);
    s.elapsedMs += used;
    if (budget < remaining / rate) {
      const fraction = used * rate / remaining;
      const lerp = (axis: keyof Position) => from[axis] + (end[axis] - from[axis]) * fraction;
      s.position = { x: lerp('x'), y: lerp('y'), z: lerp('z'), a: lerp('a') };
      s.inMotionMs += used * rate;
      break;
    }
    budget -= used;
    s.position = end;
    s.index++;
    s.inMotionMs = 0;
  }
  if (s.index === s.route.length) {
    return { ...endFrame(s), phase: 'completed', armed: false };
  }
  return s;
}

export function simulate(s: Simulation, action: Action): Simulation {
  const controls = virtualControls(s.target);
  if (action.type === 'reset') return simulation(s.target, s.trace);
  if (s.fault) return s;
  if (controls.exportOnly && !['start', 'pause', 'resume', 'cancel', 'stop', 'tick'].includes(action.type)) return s;
  if (controls.aliencell && ['pause', 'resume', 'stop', 'cancel'].includes(action.type)) return s;
  if (action.type === 'frame' && !controls.frame) return s;
  if (action.type === 'home' && !controls.home) return s;
  if (!controls.jog && ['origin', 'clearOrigin'].includes(action.type)) return s;
  if (action.type === 'connect') return s.connected ? s : { ...s, connected: true };
  if (!s.connected) return s;
  switch (action.type) {
    case 'disconnect':
      // Intentional disconnect is idle-only. Cable loss while moving must
      // go through fault injection, preserving unknown laser state.
      return busy(s) ? s : { ...s, connected: false, armed: false, phase: 'idle', framing: false, scheduled: null };
    case 'stop':
      return { ...endFrame(s), phase: 'stopped', armed: false, scheduled: null };
    case 'cancel':
      return busy(s) ? { ...endFrame(s), phase: 'cancelled', armed: false, scheduled: null } : s;
    case 'pause':
      return s.phase === 'running' ? { ...s, phase: 'paused' } : s;
    case 'resume':
      return s.phase === 'paused' ? { ...s, phase: 'running' } : s;
    case 'tick':
      return advance(s, action.value);
    case 'feed':
    case 'powerCap':
      return Number.isFinite(action.value)
        ? { ...s, [action.type]: action.type === 'feed'
          ? Math.min(200, Math.max(10, action.value)) : Math.min(100, Math.max(0, action.value)) }
        : s;
    case 'inject':
      return inject(s, action.fault);
    case 'schedule': {
      const at = action.at;
      if (at && (!Number.isInteger(at.step) || at.step < 1 || at.step > s.trace.length ||
        (busy(s) && (s.framing || at.step <= s.index)))) return s;
      return { ...s, scheduled: at };
    }
  }
  if (busy(s)) return s;
  switch (action.type) {
    case 'home': return { ...s, position: zero };
    case 'origin': return { ...s, origin: s.position };
    case 'clearOrigin': return { ...s, origin: zero };
    case 'arm': return controls.pedal ? { ...s, armed: !s.armed } : s;
    case 'jog': {
      if ((action.axis === 'x' || action.axis === 'y') && !controls.jog) return s;
      if ((action.axis === 'a' && !s.target.rotary) || (action.axis === 'z' && !s.target.z)) return s;
      const value = s.position[action.axis] + action.delta;
      if (!Number.isFinite(value) ||
          (action.axis === 'x' && (value < 0 || value > s.target.width)) ||
          (action.axis === 'y' && (value < 0 || value > s.target.height))) return s;
      return { ...s, position: { ...s.position, [action.axis]: value } };
    }
    case 'pedal':
    case 'start':
    case 'frame': {
      if ((action.type === 'pedal' && !s.armed) || !s.trace.length ||
          !fits(s.target, s.origin, bounds(s.trace))) return s;
      const framing = action.type === 'frame';
      return {
        ...s, phase: 'running', framing, route: framing ? frameRoute(s) : s.trace,
        index: 0, elapsedMs: 0, inMotionMs: 0, armed: false,
        position: framing ? s.position : { ...zero, x: s.origin.x, y: s.origin.y },
      };
    }
  }
}

export function faultContained(halted: Simulation, { fault, step }: ScheduledFault) {
  const blocked = [
    { type: 'resume' }, { type: 'start' }, { type: 'home' }, { type: 'frame' },
    { type: 'jog', axis: 'x', delta: 1 }, { type: 'connect' }, { type: 'pedal' },
  ] as const;
  const expected = fault === 'door' || fault === 'stuck_stop' ? 0 : null;
  // Check the expected connection independently of the injector.
  const connected = ['lost_ack', 'door', 'stuck_stop', 'corrupt', 'laser_off'].includes(fault);
  return halted.fault === fault && halted.phase === 'failed' && !halted.armed &&
    halted.connected === connected && halted.scheduled === null &&
    halted.index === step - 1 && power(halted) === expected &&
    blocked.every((action) => simulate(halted, action) === halted);
}

export function runFaultSuite(target: VirtualTarget, trace: readonly Motion[]) {
  const step = trace.findIndex((m) => m.power > 0) + 1;
  const ready = simulate(simulation(target, trace), { type: 'connect' });
  return FAULTS.map((fault) => {
    if (!step || target.kind === 'export') return { fault, status: 'untested' as const };
    const scheduled = simulate(ready, { type: 'schedule', at: { fault, step } });
    const running = simulate(scheduled, { type: 'start' });
    if (!busy(running)) return { fault, status: 'untested' as const };
    const halted = simulate(running, { type: 'tick', value: Number.MAX_SAFE_INTEGER });
    const passed = faultContained(halted, { fault, step });
    return { fault, step, unconfirmed: halted.unconfirmed, connected: halted.connected,
      status: passed ? 'passed' as const : 'failed' as const };
  });
}
