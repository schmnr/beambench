// Internal release check. Feed actual compiler output to the desktop reducer
// one job at a time. Neither side loads saved profiles or connects to a device.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, writeFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { frameBounds, power, runFaultSuite, simulate, simulation, summarizeMatrix, virtualControls } from '../tauri-app/src/utils/virtualMachine.ts';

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
const escape = text => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
const synthetic = id => id === 'focus' || id === 'rotary';
const reasons = summarizeMatrix([]).by_reason;
const checks = {
  rejected: 'Requested operation refused',
  no_rotary_support: 'Driver reports no generic rotary support',
  unpowered_dwell: 'Timed pauses without power in replay',
  binary_only: 'On/off output with a warning',
  simulated_lift_only: 'Focus motion with a simulated lift only',
};
const verified = Object.fromEntries(Object.keys(checks).map(key => [key, 0]));

// A single adapter limitation can affect many stock configurations.
// Keep every affected target accessible inside its group.
function exclusions(targets, rows) {
  const byId = new Map(targets.map(t => [t.id, t]));
  const groups = new Map();
  for (const row of rows) {
    if (row.status !== 'unsupported') continue;
    const target = byId.get(row.target_id);
    const cells = [row.reason.replaceAll('_', ' '), target.driver, row.fixture_id, checks[row.limitation_check], row.detail];
    const key = JSON.stringify(cells);
    if (!groups.has(key)) groups.set(key, { cells, names: [] });
    groups.get(key).names.push(target.name + ' (' + target.id + ')');
  }
  const sorted = [...groups.values()].sort((a, b) => a.cells.join().localeCompare(b.cells.join(), 'en'));
  return sorted.map(({ cells, names }) =>
    `<tr>${cells.map(v => '<td>' + escape(v) + '</td>').join('')}<td><details><summary>${names.length}</summary>${names.map(escape).join('<br>')}</details></td></tr>`).join('');
}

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
const presets = targets.flatMap(t => t.preset_id ? [t.preset_id] : []);
assert.equal(new Set(targets.map(t => t.id)).size, targets.length, 'Duplicate target');
assert.equal(new Set(presets).size, presets.length, 'Duplicate preset coverage');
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
    assert.equal(row.scope, synthetic(job.id) ? 'synthetic_accessory' : 'standard');
    assert.equal(!!trace, row.status === 'passed');
    if (row.status === 'unsupported') {
      assert.ok(Object.hasOwn(reasons, row.reason) && row.detail.trim(), 'Missing reason');
      assert.ok(Object.hasOwn(checks, row.limitation_check), `Unchecked exclusion for ${target.id} / ${job.id}`);
      verified[row.limitation_check]++;
    } else {
      assert.equal(row.reason, undefined);
      assert.equal(row.limitation_check, undefined);
    }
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
      const label = row.reason?.replaceAll('_', ' ') ?? row.status;
      cells.push(`<td title="${escape(row.detail)}">${row.status === 'passed' ? tile(target, trace.motions) : escape(label)}</td>`);
    }
    if (!['passed', 'unsupported'].includes(row.status)) console.error(target.id, job.id, row.detail);
  }
  if (cells.length) sheet.push(`<tr><th>${escape(target.name)}</th>${cells.join('')}</tr>`);
}
assert.ok((await lines.next()).done, 'Unexpected matrix records');
assert.equal((await exited)[0], 0);
const summary = {
  ...summarizeMatrix(rows), replays, controls, limitation_checks: verified,
  faults: fault_suites.reduce((n, suite) => n + suite.scenarios.length, 0),
};
const report = { version, simulation_only: true, generated_at: new Date().toISOString(),
  summary, cancelled: false, targets, fixtures, rows, fault_suites };
mkdirSync(directory, { recursive: true });
writeFileSync(directory + '/report.json', JSON.stringify(report, null, 2));
writeFileSync(directory + '/paths.html', `<!doctype html><meta charset="utf-8">
<title>Virtual controller paths · ${escape(version)}</title>
<style>body{font:14px system-ui;color:#20344b;margin:2rem}table{border-collapse:collapse;width:100%;table-layout:fixed;min-width:960px}th,td{border:1px solid #d5dfe6;padding:8px;text-align:center}th{background:#f1f6fa}thead th{position:sticky;top:0}svg{width:100%;height:120px;overflow:hidden}td{color:#53677d}summary{cursor:pointer;font-weight:600}details table{margin:1rem 0;table-layout:auto}details td{text-align:left}details td:last-child{text-align:right}</style>
<h1>Virtual controller paths · ${escape(version)}</h1>
<p>Across ${targets.length} distinct targets covering ${presets.length} presets, <strong>${summary.standard_passed}</strong> standard checks and <strong>${summary.synthetic_passed}</strong> simulated accessory checks passed. ${summary.failed} failed and ${summary.untested} were untested.</p>
<p>${summary.unsupported} unsupported · ${Object.entries(summary.by_reason).map(([key, n]) => n+' '+key.replaceAll('_',' ')).join(' · ')}</p>
<p>Offline checks for those limitations found ${verified.rejected} refusals, ${verified.no_rotary_support} targets without generic rotary support, ${verified.unpowered_dwell} with unpowered pauses in replay, ${verified.binary_only} conversions to on/off output and ${verified.simulated_lift_only} focus changes with a simulated lift. These checks do not establish hardware support.</p>
<details><summary>Unsupported checks by driver and job</summary>
<table><thead><tr><th>Reason</th><th>Driver</th><th>Job</th><th>Observed behavior</th><th>Explanation</th><th>Targets</th></tr></thead>
<tbody>${exclusions(targets, rows)}</tbody></table></details>
<p>Simulated XY moves, cropped around the marks. Orange shows power and dots. Blue shows travel. See the <a href="report.json">full report</a> for preset checks and faults.</p>
<table><thead><tr><th>Controller</th>${fixtures.map(f => '<th>'+escape(f.name)+(synthetic(f.id) ? '<br><small>Simulated accessory</small>' : '')+'</th>').join('')}</tr></thead>
<tbody>${sheet.join('')}</tbody></table>`);
console.log(summary, directory);
assert.ok(targets.some(t => t.kind === 'controller'));
assert.equal(rows.length, targets.length * fixtures.length);
assert.equal(fault_suites.length, targets.filter(t => t.kind === 'controller' ||
  (t.kind === 'preset' && rows.some(r => r.target_id === t.id && r.fixture_id === 'vector' && r.status === 'passed'))).length,
  'Missing controller or preset fault coverage');
const passed = summary.standard_passed + summary.synthetic_passed;
if (!summary.standard_passed || !summary.synthetic_passed || !controls ||
    replays !== passed || passed + summary.unsupported !== rows.length) process.exitCode = 1;
