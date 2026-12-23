import { describe, expect, it } from 'vitest';
import { FAULTS, faultContained, frameBounds, power, runFaultSuite, simulate, simulation, summarizeMatrix, virtualControls, type Action } from '../virtualMachine';
import type { MatrixRow, Motion, UnsupportedReason, VirtualTarget } from '../../services/virtualMachineService';

const target: VirtualTarget = {
  id: 'controller:grbl', name: 'GRBL', kind: 'controller', driver: 'grbl', width: 100, height: 80,
  galvo: false, z: true, rotary: true, origin: 'top_left',
};
const move = (x: number, power: number): Motion => ({ x, y: 4, z: 0, a: 0, power, ms: 100, command: 'G1' });
const trace = [move(10, 0), move(20, 45), move(20, 50), move(80, 25), move(0, 0)];
const ready = simulate(simulation(target, trace), { type: 'connect' });
const start = { type: 'start' } as const;
const tick = (value: number) => ({ type: 'tick', value } as const);

describe('virtual coverage', () => {
  it('does not offer frame or pedal actions for restricted BSL targets', () => {
    const bsl = { ...target, driver: 'bsl', galvo: true, status_only: true };
    expect(virtualControls(bsl)).toMatchObject({ frame: false, pedal: false, jog: false });
  });

  const row: MatrixRow = {
    target_id: target.id, fixture_id: 'vector', status: 'passed', scope: 'standard',
    detail: '', motions: 5, ms: 500, fidelity: 'test',
  };

  it('keeps standard and accessory passes separate while counting every failure and skipped reason', () => {
    const reasons: UnsupportedReason[] = ['driver_unsupported', 'mode_restriction', 'hardware_limit', 'simulator_gap', 'unverified'];
    const summary = summarizeMatrix([
      row,
      { ...row, scope: 'synthetic_accessory', fixture_id: 'focus' },
      { ...row, scope: 'synthetic_accessory', fixture_id: 'rotary', status: 'failed' },
      { ...row, status: 'untested' },
      ...reasons.map((reason) => ({ ...row, status: 'unsupported' as const, reason })),
      { ...row, status: 'unsupported' },
    ]);
    expect(summary).toEqual({
      checks: 10, standard_passed: 1, synthetic_passed: 1, failed: 1, untested: 1, unsupported: 6,
      by_reason: { hardware_limit: 1, driver_unsupported: 1, simulator_gap: 1, unverified: 2, mode_restriction: 1 },
    });
  });

  it('never promotes a pass with missing scope into standard coverage', () => {
    const legacy = JSON.parse(JSON.stringify({ ...row, scope: undefined }));
    expect(summarizeMatrix([legacy])).toMatchObject({ checks: 1, standard_passed: 0, synthetic_passed: 0, untested: 1 });
  });
});

describe('virtual motion and controls', () => {
  it('keeps interpolation, pause, overrides, dwell timing, resume, cancel and completion deterministic', () => {
    const running = [start, { type: 'feed', value: 200 }, { type: 'powerCap', value: 30 }, tick(75)]
      .reduce((state, action) => simulate(state, action as Action), ready);
    expect(running.position.x).toBe(15);
    expect(power(running)).toBe(30);
    expect(simulate(running, { type: 'disconnect' })).toBe(running);
    const paused = simulate(running, { type: 'pause' });
    expect(power(paused)).toBe(0);
    expect(simulate(paused, tick(1000))).toBe(paused);
    expect(simulate(paused, { type: 'disconnect' })).toBe(paused);
    const resumed = simulate(paused, { type: 'resume' });
    expect(power(resumed)).toBe(30);
    const dwell = simulate(resumed, tick(100));
    expect(dwell).toMatchObject({ index: 2, inMotionMs: 75 });
    expect(simulate(dwell, tick(125))).toMatchObject({ phase: 'completed', elapsedMs: 300 });
    for (const type of ['stop', 'cancel'] as const) {
      const stopped = simulate(dwell, { type });
      expect(power(stopped)).toBe(0);
      expect(simulate(stopped, { type: 'resume' })).toBe(stopped);
    }
    expect(trace[1].power).toBe(45);
  });

  it('checks shifted job bounds, traces the marking extent without power and excludes park', () => {
    expect(frameBounds([move(40, 50)])).toEqual({ x0: 0, y0: 0, x1: 40, y1: 4 });
    expect(frameBounds(trace)).toMatchObject({ x0: 10, x1: 80 });
    const jogged = simulate(ready, { type: 'jog', axis: 'x', delta: 15 });
    const origin = simulate(jogged, { type: 'origin' });
    const frame = simulate(origin, { type: 'frame' });
    expect(frame.route.map((m) => m.x)).toEqual([25, 95, 95, 25, 25]);
    expect(frame.route.every((m) => m.power === 0)).toBe(true);
    for (const action of [tick(10_000), { type: 'cancel' }, { type: 'stop' }, { type: 'inject', fault: 'usb' }] as const) {
      const ended = simulate(frame, action);
      expect(ended).toMatchObject({ framing: false, index: 0, inMotionMs: 0 });
      expect(ended.route).toBe(trace);
    }
    expect(simulate(simulate(origin, start), tick(100)).position.x).toBe(25);
    const shifted = simulate(simulate(origin, { type: 'jog', axis: 'x', delta: 10 }), { type: 'origin' });
    expect(simulate(shifted, start)).toBe(shifted);
    expect(simulate(shifted, { type: 'jog', axis: 'x', delta: -40 })).toBe(shifted);
    expect(simulate(shifted, { type: 'home' }).position.x).toBe(0);
  });

  it('requires a pedal arm and respects the available axes', () => {
    expect(simulate(ready, { type: 'arm' })).toBe(ready);
    const jcz = { ...ready, target: { ...target, galvo: true, driver: 'jcz' } };
    expect(simulate(jcz, { type: 'pedal' })).toBe(jcz);
    expect(simulate(simulate(jcz, { type: 'arm' }), { type: 'pedal' })).toMatchObject({ phase: 'running', armed: false });
    for (const axis of ['z', 'a'] as const) {
      const jog = { type: 'jog', axis, delta: 10 } as const;
      expect(simulate(jcz, jog).position[axis]).toBe(10);
      const disabled = { ...ready, target: { ...target, z: false, rotary: false } };
      expect(simulate(disabled, jog)).toBe(disabled);
    }
  });

  it.each(['aliencell_wifi', 'xtool_d1', 'xtool_m1', 'jcz', 'xtool_v2'])('gates unsupported %s actions', (driver) => {
    const state = { ...ready, target: { ...target, driver, model: 'p2s' } };
    expect(simulate(state, { type: 'home' })).toBe(state);
    expect(simulate(state, { type: 'jog', axis: 'x', delta: 5 })).toBe(state);
    const frame = simulate(state, { type: 'frame' });
    if (['xtool_m1', 'xtool_v2'].includes(driver)) expect(frame).toBe(state);
    else expect(frame.framing).toBe(true);
    if (driver === 'aliencell_wifi') {
      const firing = simulate(simulate(state, start), tick(125));
      for (const type of ['pause', 'cancel', 'stop', 'disconnect'] as const) expect(simulate(firing, { type })).toBe(firing);
      expect(power(firing)).toBe(45);
    }
  });

  it('allows Generic GRBL jog and framing without a homing command', () => {
    const generic = { ...ready, target: { ...target, driver: 'generic_grbl', id: 'profile:p2' } };
    const jogged = simulate(generic, { type: 'jog', axis: 'x', delta: 2 });
    expect(jogged.position.x).toBe(2);
    expect(simulate(jogged, { type: 'home' })).toBe(jogged);
    expect(simulate(jogged, { type: 'frame' }).framing).toBe(true);
  });

  it('limits export-only targets to playback', () => {
    const offline = simulation({ ...target, kind: 'export' }, trace);
    expect(simulate(offline, start).phase).toBe('running');
    expect(simulate(offline, { type: 'inject', fault: 'door' })).toBe(offline);
    expect(simulate(offline, { type: 'frame' })).toBe(offline);
  });
});

describe('modeled faults', () => {
  it.each(FAULTS)('locks motion on %s at the exact requested step even on a large tick', (fault) => {
    const scheduled = simulate(ready, { type: 'schedule', at: { fault, step: 2 } });
    const halted = simulate(simulate(scheduled, start), tick(30_000));
    expect(halted).toMatchObject({ phase: 'failed', fault, scheduled: null, index: 1, position: { x: 10 } });
    const linkLost = ['usb', 'network', 'shutdown', 'reset'].includes(fault);
    expect(halted.connected).toBe(!linkLost);
    expect(faultContained(halted, { fault, step: 2 })).toBe(true);
    expect(faultContained({ ...halted, connected: linkLost }, { fault, step: 2 })).toBe(false);
    expect(power(halted)).toBe(['door', 'stuck_stop'].includes(fault) ? 0 : null);
    for (const type of ['pause', 'resume', 'start', 'stop', 'cancel', 'connect', 'disconnect', 'home', 'arm', 'pedal'] as const) {
      expect(simulate(halted, { type })).toBe(halted);
    }
    expect(simulate(halted, { type: 'reset' })).toMatchObject({ fault: null, connected: false, phase: 'idle' });
  });

  it('distinguishes no evidence from successful checks', () => {
    expect(runFaultSuite(target, []).every((row) => row.status === 'untested')).toBe(true);
    expect(runFaultSuite(target, trace).every((row) => row.status === 'passed')).toBe(true);
  });
});
