// Internal release check. Feed actual compiler output to the desktop reducer
// one job at a time. Neither side loads saved profiles or connects to a device.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, writeFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { frameBounds, power, runFaultSuite, simulate, simulation, virtualControls } from '../tauri-app/src/utils/virtualMachine.ts';

const root = fileURLToPath(new URL('../', import.meta.url));
const directory = fileURLToPath(new URL('../target/virtual-machines/', import.meta.url));
const tick = { type: 'tick', value: Number.MAX_SAFE_INTEGER };
const send = (state, type) => simulate(state, { type });

function checkPlayback(target, moves) {
  const ready = send(simulation(target, moves), 'connect');
  const running = send(ready, 'start');
  assert.equal(running.phase, 'running');
  const done = simulate(running, tick);
  assert.equal(done.phase, 'completed');
  assert.equal(done.index, moves.length);
  assert.equal(power(done), 0);
  for (const axis of ['x', 'y', 'z', 'a']) assert.equal(done.position[axis], moves.at(-1)[axis]);
  return ready;
}

function checkControls(ready) {
  const controls = virtualControls(ready.target);
  assert.equal(send(ready, 'disconnect').connected, false);
  if (controls.jog) {
    const jog = simulate(ready, { type: 'jog', axis: 'x', delta: 1 });
    assert.equal(jog.position.x, 1);
    assert.equal(send(jog, 'origin').origin.x, 1);
    if (controls.home) assert.equal(send(jog, 'home').position.x, 0);
  }
  if (controls.frame) {
    const frame = send(ready, 'frame');
    assert.ok(frame.framing && frame.route.every(m => m.power === 0));
    assert.equal(simulate(frame, tick).phase, 'completed');
  }
  if (controls.pedal) {
    assert.equal(send(ready, 'pedal').phase, 'idle');
    assert.equal(send(send(ready, 'arm'), 'pedal').phase, 'running');
  }
  const running = send(ready, 'start');
  if (controls.aliencell) {
    for (const action of ['pause', 'cancel', 'stop']) assert.equal(send(running, action), running);
    return;
  }
  const paused = send(running, 'pause');
  assert.equal(paused.phase, 'paused');
  assert.equal(power(paused), 0);
  assert.equal(send(paused, 'resume').phase, 'running');
  assert.equal(send(paused, 'cancel').phase, 'cancelled');
  const stopped = send(running, 'stop');
  assert.equal(stopped.phase, 'stopped');
  assert.equal(power(stopped), 0);
}

// A compact inspection sheet for each controller, including both endpoints
// of powered segments. Preserve relative power without drawing the initial
// approach across an entire machine bed at thumbnail scale.
const escape = text => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
function tile(target, moves) {
  const { x0, y0, x1, y1 } = frameBounds(moves);
  const span = Math.max(x1 - x0, y1 - y0, 1);
  const pad = span * 0.27;
  const travel = [], burns = [];
  const x = m => target.origin === 'top_right' ? x1 - m.x : m.x - x0;
  const y = m => target.origin === 'bottom_left' ? y1 - m.y : m.y - y0;
  for (const [i, m] of moves.entries()) {
    const from = moves[i - 1] ?? { x: 0, y: 0 };
    if (from.x === m.x && from.y === m.y) {
      if (m.power > 0) burns.push(`<circle cx="${x(m)}" cy="${y(m)}" r="${span/45}" fill="#ea6434"/>`);
      continue;
    }
    const attrs = m.power ? `stroke="#ea6434" opacity="${0.28 + m.power * 0.0072}"` : 'stroke="#b3c8db"';
    (m.power ? burns : travel).push(`<path ${attrs} d="M${x(from)} ${y(from)}L${x(m)} ${y(m)}"/>`);
  }
  return `<svg viewBox="${-pad} ${-pad} ${x1-x0+2*pad} ${y1-y0+2*pad}" stroke-width="${span/80}" stroke-linecap="round">${travel.join('')}${burns.join('')}</svg>`;
}

const child = spawn('cargo', [
  'run', '--locked', '-p', 'beambench-service', '--features', 'test-center', '--example', 'virtual_matrix',
], { cwd: root, stdio: ['ignore', 'pipe', 'inherit'] });
const exited = once(child, 'close');
const lines = createInterface({ input: child.stdout, crlfDelay: Infinity })[Symbol.asyncIterator]();
const header = await lines.next();
assert.ok(!header.done, 'Virtual matrix failed to start');
const [version, { targets, fixtures }] = JSON.parse(header.value);
const rows = [], fault_suites = [], sheet = [];
let replays = 0, controls = 0;
for (const target of targets) {
  const cells = [];
  for (const job of fixtures) {
    const result = await lines.next();
    assert.ok(!result.done, `Missing ${target.id} / ${job.id}`);
    const [row, trace] = JSON.parse(result.value);
    assert.equal(row.target_id, target.id);
    assert.equal(row.fixture_id, job.id);
    rows.push(row);
    if (row.status === 'passed') {
      try {
        const ready = checkPlayback(target, trace.motions);
        replays++;
        if (target.kind !== 'export' && job.id === 'vector') {
          const scenarios = runFaultSuite(target, trace.motions);
          fault_suites.push({ target_id: target.id, fixture_id: job.id, scenarios });
          assert.equal(scenarios.length, 9);
          assert.ok(scenarios.every(s => s.status === 'passed'), 'Fault suite failed');
          checkControls(ready);
          controls++;
        }
      } catch (error) {
        row.status = 'failed';
        row.detail = error.message;
      }
    }
    if (target.kind !== 'preset') {
      cells.push(`<td>${row.status === 'passed' ? tile(target, trace.motions) : row.status}</td>`);
    }
    if (!['passed', 'unsupported'].includes(row.status)) console.error(target.id, job.id, row.detail);
  }
  if (cells.length) sheet.push(`<tr><th>${escape(target.name)}</th>${cells.join('')}</tr>`);
}
assert.ok((await lines.next()).done, 'Unexpected matrix records');
assert.equal((await exited)[0], 0);
const count = status => rows.filter(r => r.status === status).length;
const summary = {
  checks: rows.length, passed: count('passed'), unsupported: count('unsupported'),
  failed: count('failed'), untested: count('untested'), replays, controls,
  faults: fault_suites.reduce((n, suite) => n + suite.scenarios.length, 0),
};
const report = { version, simulation_only: true, generated_at: new Date().toISOString(),
  summary, cancelled: false, targets, fixtures, rows, fault_suites };
mkdirSync(directory, { recursive: true });
writeFileSync(directory + '/report.json', JSON.stringify(report, null, 2));
writeFileSync(directory + '/paths.html', `<!doctype html><meta charset="utf-8">
<title>Virtual controller paths · ${escape(version)}</title>
<style>body{font:14px system-ui;color:#20344b;margin:2rem}table{border-collapse:collapse;width:100%;table-layout:fixed;min-width:960px}th,td{border:1px solid #d5dfe6;padding:8px;text-align:center}th{background:#f1f6fa}thead th{position:sticky;top:0}svg{width:100%;height:120px;overflow:hidden}td{color:#667890}</style>
<h1>Virtual controller paths · ${escape(version)}</h1>
<p>Simulated XY moves, cropped around the marks. Orange shows power and dots. Blue shows travel. See the <a href="report.json">full report</a> for preset checks and faults.</p>
<table><thead><tr><th>Controller</th>${fixtures.map(f => '<th>'+escape(f.name)+'</th>').join('')}</tr></thead>
<tbody>${sheet.join('')}</tbody></table>`);
console.log(summary, directory);
assert.ok(targets.some(t => t.kind === 'controller'));
assert.equal(rows.length, targets.length * fixtures.length);
assert.equal(fault_suites.length, targets.filter(t => t.kind === 'controller' ||
  (t.kind === 'preset' && rows.some(r => r.target_id === t.id && r.fixture_id === 'vector' && r.status === 'passed'))).length,
  'Missing controller or preset fault coverage');
if (!summary.passed || !controls || summary.passed + summary.unsupported !== rows.length) process.exitCode = 1;
