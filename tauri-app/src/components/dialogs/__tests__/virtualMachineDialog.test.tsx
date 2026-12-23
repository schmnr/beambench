import '@testing-library/jest-dom/vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { chooseOptionByValue, optionValues } from '../../../test-utils/selectHelpers';
import { runMatrix } from '../../../services/virtualMachineMatrix';
import { virtualMachineService, type MatrixRow, type VirtualCatalog, type VirtualTarget, type VirtualTrace } from '../../../services/virtualMachineService';
import { VirtualMachineDialog } from '../VirtualMachineDialog';
import { makeJobProgress, makeMachineStatus } from '../../../test-utils/projectFixtures';
import { useFootPedalStore } from '../../../stores/footPedalStore';
import { useAutoStartStore } from '../../../stores/autoStartStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useRemoteHostStore, type RemoteSnapshot } from '../../../stores/remoteHostStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

const remoteIdle: RemoteSnapshot = {
  protocol_version: 1, boot_id: '1', owned: true, transfer_id: null, consumed: false, busy: false,
  project_name: null, profiles: [], active_profile_id: null, progress: null,
  machine: {
    controller_family: null, controller_model: null, controller_driver: null, controller_selection: null,
    experimental_mode: false, product_tier: null, evidence_state: null, transport_kind: null,
    capabilities: null, session_state: 'disconnected',
  },
};
const remote = { enabled: true, configured: true, online: true, snapshot: remoteIdle };
const initialRemote = useRemoteHostStore.getState();
const grbl: VirtualTarget = {
  id: 'controller:grbl', name: 'GRBL USB', kind: 'controller', driver: 'grbl', width: 100, height: 80,
  galvo: false, z: true, rotary: true, origin: 'top_right',
};
const catalog: VirtualCatalog = {
  targets: [
    { ...grbl, id: 'export:hpgl', name: 'HPGL', driver: 'hpgl', kind: 'export', origin: 'bottom_left' },
    grbl,
  ],
  fixtures: [{ id: 'vector', name: 'Test vector' }],
  has_project: true,
};
const trace: VirtualTrace = {
  motions: [
    { x: 10, y: 10, z: 0, a: 0, power: 0, ms: 100, command: 'G0 X10 Y10' },
    { x: 20, y: 10, z: 1, a: 30, power: 45, ms: 6000, command: 'G1 X20 Y10' },
    { x: 20, y: 20, z: 1, a: 45, power: 25, ms: 6000, command: 'G1 X20 Y20' },
  ],
  fidelity: 'test decoding', warnings: [],
};
const row: MatrixRow = {
  target_id: grbl.id, fixture_id: 'vector', status: 'passed', scope: 'standard', motions: 3,
  ms: 12100, fidelity: 'test decoding', detail: 'vector OK',
};
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }));

beforeEach(() => {
  vi.mocked(invoke).mockImplementation(async (command: string) => {
    switch (command) {
      case 'virtual_machine_catalog': return catalog;
      case 'virtual_machine_trace': return trace;
      case 'virtual_machine_matrix': return [row];
      case 'save_virtual_machine_report': return true;
      default: throw new Error(command);
    }
  });
});
afterEach(() => {
  cleanup();
  useRemoteHostStore.setState(initialRemote, true);
  vi.restoreAllMocks();
  vi.mocked(invoke).mockReset();
});

describe('isolated virtual machine', () => {
  it.each([
    ['a pending remote command', () => useRemoteHostStore.setState({ ...remote, busy: true })],
    ['an unknown remote state', () => useRemoteHostStore.setState({ ...remote, snapshot: null })],
    ['a busy remote host', () => useRemoteHostStore.setState({ ...remote, snapshot: { ...remoteIdle, busy: true } })],
    ['a remote connection', () => useRemoteHostStore.setState({
      ...remote, snapshot: { ...remoteIdle, machine: { ...remoteIdle.machine, session_state: 'ready' } },
    })],
    ['a remote job while polling is offline', () => useRemoteHostStore.setState({
      ...remote, online: false, snapshot: { ...remoteIdle, progress: makeJobProgress({ state: 'running' }) },
    })],
    ['a paused remote job', () => useRemoteHostStore.setState({
      ...remote, snapshot: { ...remoteIdle, progress: makeJobProgress({ state: 'paused' }) },
    })],
    ['an active job', () => useMachineStore.setState({ jobProgress: makeJobProgress({ state: 'running' }) })],
    ['a paused job', () => useMachineStore.setState({ sessionState: 'paused' })],
    ['a pending frame', () => useMachineStore.setState({ activeJobPurpose: 'frame' })],
    ['a BSL frame', () => useMachineStore.setState({ bslFrame: { id: 'frame', projectId: 'id' } })],
    ['controller motion', () => useMachineStore.setState({ machineStatus: makeMachineStatus({ run_state: 'run' }) })],
    ['an armed pedal', () => useFootPedalStore.setState({ armed: true })],
    ['a pending pedal', () => useFootPedalStore.setState({ armRequested: true })],
    ['automatic start', () => useAutoStartStore.setState({ countdown: { number: 2, wanted: 3, endsAt: Date.now() + 6000 } })],
  ] as const)('yields to %s both on launch and when already open, leaving the machine untouched', async (_, trigger) => {
    const machine = useMachineStore.getState();
    const pedal = useFootPedalStore.getState();
    const auto = useAutoStartStore.getState();
    const push = vi.spyOn(useNotificationStore.getState(), 'push').mockReturnValue('notice');
    const close = vi.fn();
    try {
      const { unmount } = render(<VirtualMachineDialog onClose={close} />);
      await screen.findByText('G0 X10 Y10');
      vi.mocked(invoke).mockClear();
      act(trigger);
      expect(close).toHaveBeenCalledOnce();
      expect(screen.queryByTestId('virtual-machine-center')).toBeNull();
      expect(push).toHaveBeenCalledWith(expect.stringMatching(useRemoteHostStore.getState().enabled ? /remote host/i : /real machine/i), 'warning');
      unmount();
      render(<VirtualMachineDialog onClose={close} />);
      expect(screen.queryByTestId('virtual-machine-center')).toBeNull();
      expect(close).toHaveBeenCalledTimes(2);
      expect(invoke).not.toHaveBeenCalled();
    } finally {
      cleanup();
      useMachineStore.setState(machine, true);
      useFootPedalStore.setState(pedal, true);
      useAutoStartStore.setState(auto, true);
    }
  });

  it('permits a confirmed disconnected host and ignores stale snapshots in local mode', async () => {
    useRemoteHostStore.setState(remote);
    const close = vi.fn();
    render(<VirtualMachineDialog onClose={close} />);
    await screen.findByText('G0 X10 Y10');
    act(() => useRemoteHostStore.setState({ enabled: false, snapshot: { ...remoteIdle, busy: true } }));
    expect(close).not.toHaveBeenCalled();
  });

  it('uses a compiled rotary workspace for bed orientation and motion limits without changing the catalog', async () => {
    vi.spyOn(virtualMachineService, 'trace').mockResolvedValueOnce({
      ...trace, width: 150, height: 55, motions: [...trace.motions, { ...trace.motions[1], x: 149 }],
    });
    render(<VirtualMachineDialog onClose={vi.fn()} />);
    await screen.findByText('G0 X10 Y10');
    expect(screen.getByText(/150 × 55/)).toBeVisible();
    expect(screen.getByTestId('virtual-axes')).toHaveAttribute('transform', 'translate(150 0) scale(-1 1)');
    click('Connect');
    click('Start');
    expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
    expect(grbl).toMatchObject({ width: 100, height: 80 });
  });

  it('traces decoded commands, zooms, pauses and locks on an unconfirmed stop without live IPC', async () => {
    const machine = useMachineStore.getState();
    const project = useProjectStore.getState();
    render(<VirtualMachineDialog onClose={vi.fn()} />);
    await screen.findByText('G0 X10 Y10');
    expect(invoke).toHaveBeenCalledWith('virtual_machine_trace', { targetId: 'controller:grbl', fixtureId: 'vector' });
    expect(screen.getByTestId('virtual-axes')).toHaveAttribute('transform', 'translate(100 0) scale(-1 1)');
    const marks = screen.getAllByTestId('virtual-mark');
    expect(marks[0].getAttribute('opacity')).not.toBe(marks[1].getAttribute('opacity'));
    const bed = screen.getByRole('img', { name: 'Trace' });
    const full = bed.getAttribute('viewBox');
    click('Zoom to fit');
    expect(bed.getAttribute('viewBox')).not.toBe(full);
    fireEvent.change(screen.getByRole('slider', { name: 'Trace' }), { target: { value: '2' } });
    expect(screen.getByText('G1 X20 Y10')).toBeVisible();
    expect(screen.getByText(/Z 1.00 · A 30.00°/)).toBeVisible();
    click('Connect');
    click('Start');
    click('Pause');
    expect(screen.getByRole('button', { name: 'Disconnect' })).toBeDisabled();
    click('Resume');
    await chooseOptionByValue('Simulated faults', 'laser_off');
    click('Inject now');
    expect(screen.getByRole('alert')).toHaveTextContent(/off unconfirmed/i);
    expect(screen.getByRole('button', { name: 'Start' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Home' })).toBeDisabled();
    click('Reset simulation');
    expect(screen.getByRole('button', { name: 'Connect' })).toBeEnabled();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(useMachineStore.getState()).toBe(machine);
    expect(useProjectStore.getState()).toBe(project);
  });

  it('filters targets, ignores a stale compilation and allows only playback on export targets', async () => {
    let finish!: (value: typeof trace) => void;
    vi.spyOn(virtualMachineService, 'trace').mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    render(<VirtualMachineDialog onClose={vi.fn()} />);
    fireEvent.change(await screen.findByRole('searchbox'), { target: { value: 'hpgl' } });
    await chooseOptionByValue('Machine', 'export:hpgl');
    await screen.findByText('G0 X10 Y10');
    await act(async () => { finish({ ...trace, warnings: ['obsolete'] }); });
    expect(screen.queryByText('obsolete')).toBeNull();
    expect(screen.getByTestId('virtual-axes')).toHaveAttribute('transform', 'translate(0 80) scale(1 -1)');
    expect(screen.queryByRole('button', { name: 'Connect' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Inject now' })).toBeNull();
    await chooseOptionByValue('Test job', 'current');
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('virtual_machine_trace', { targetId: 'export:hpgl', fixtureId: 'current' }));
  });

  it('exports matrix results with untested gaps and the simulated fault suite through the native save dialog', async () => {
    render(<VirtualMachineDialog onClose={vi.fn()} />);
    await screen.findByText('G0 X10 Y10');
    fireEvent.click(screen.getByRole('tab', { name: 'Release matrix' }));
    click('Simulate checks');
    await screen.findByText('vector OK');
    click('Save Report to File');
    await screen.findByText('Saved');
    const payload = vi.mocked(invoke).mock.calls.find(([command]) => command === 'save_virtual_machine_report')?.[1];
    expect(payload).toEqual({ contents: expect.any(String) });
    const report = JSON.parse((payload as { contents: string }).contents);
    expect(report).toMatchObject({
      simulation_only: true, cancelled: false, rows: [{ status: 'untested' }, row],
      summary: { checks: 2, standard_passed: 1, synthetic_passed: 0, untested: 1 },
      fault_suites: [{ target_id: grbl.id, fixture_id: 'vector' }],
    });
    expect(report.fault_suites[0].scenarios).toHaveLength(9);
    expect(report.fault_suites[0].scenarios).toContainEqual(expect.objectContaining({
      fault: 'laser_off', step: 2, status: 'passed', unconfirmed: true,
    }));
  });

  it('finds the controller by preset name and ID and checks it once', async () => {
    const shared: VirtualTarget = {
      ...grbl, driver: 'xtool_v2', id: 'controller:xtool_v2_p2', name: 'xTool P2',
      preset_id: 'xtool_v2_p2', preset_name: 'P2 CO2 factory preset',
    };
    vi.spyOn(virtualMachineService, 'catalog').mockResolvedValue({ ...catalog, targets: [grbl, shared] });
    const matrix = vi.spyOn(virtualMachineService, 'matrix').mockResolvedValue([row, { ...row, target_id: shared.id }]);
    render(<VirtualMachineDialog onClose={vi.fn()} />);
    const search = await screen.findByRole('searchbox');
    for (const query of ['co2 factory', `preset:${shared.preset_id}`]) {
      fireEvent.change(search, { target: { value: query } });
      expect(optionValues('Machine').filter((id) => id === shared.id)).toHaveLength(1);
    }
    fireEvent.click(screen.getByRole('tab', { name: 'Release matrix' }));
    click('Simulate checks');
    await screen.findByRole('button', { name: 'Standard pass 2' });
    expect(matrix).toHaveBeenCalledExactlyOnceWith([grbl.id, shared.id]);
  });

  it('separates accessory output and filters exclusions by reported reason', async () => {
    const ruida = { ...grbl, driver: 'ruida', id: 'controller:ruida', name: 'Ruida' };
    const catalogWithAxes: VirtualCatalog = {
      ...catalog, targets: [grbl, ruida],
      fixtures: [...catalog.fixtures, { id: 'rotary', name: 'Rotary' }, { id: 'focus', name: 'Focus' }],
    };
    vi.spyOn(virtualMachineService, 'catalog').mockResolvedValue(catalogWithAxes);
    const warning = 'Reverse direction only affects the test turn.';
    vi.spyOn(virtualMachineService, 'trace').mockImplementation(async (_, fixture) =>
      fixture === 'rotary' ? { ...trace, warnings: [warning] } : trace);
    const skip: MatrixRow = { ...row, fixture_id: 'focus', scope: 'synthetic_accessory', status: 'unsupported', ms: 0, motions: 0 };
    vi.spyOn(virtualMachineService, 'matrix').mockResolvedValue([
      row,
      { ...row, target_id: ruida.id, scope: 'synthetic_accessory', fixture_id: 'rotary', detail: 'Virtual rotation' },
      { ...skip, reason: 'hardware_limit', detail: 'Fixed head' },
      { ...skip, target_id: ruida.id, reason: 'unverified', detail: 'Unknown lift' },
    ]);
    render(<VirtualMachineDialog onClose={vi.fn()} />);
    await screen.findByText('G0 X10 Y10');
    expect(screen.getByText(/simulate optional accessories/i)).toBeVisible();
    fireEvent.click(screen.getByRole('tab', { name: 'Release matrix' }));
    click('Simulate checks');
    await screen.findByRole('button', { name: 'Standard pass 1' });
    click('Unsupported 2');
    expect(screen.queryByText('vector OK')).toBeNull();
    click('Hardware limit · 1');
    expect(screen.getByText('Fixed head')).toBeVisible();
    expect(screen.queryByText('Unknown lift')).toBeNull();
    click('Unverified · 1');
    expect(screen.getByText('Unknown lift')).toBeVisible();
    expect(screen.queryByText('Fixed head')).toBeNull();
    click('Accessory pass 1');
    expect(screen.getByText('Virtual rotation')).toBeVisible();
    expect(screen.getByText('Virtual accessory')).toBeVisible();
    expect(screen.queryByText('Unknown lift')).toBeNull();
    click('Steps · 3 · 12.10 s');
    expect(await screen.findByText(warning)).toBeVisible();
  });

  it('limits batches to twelve, preserves errors and stops submitting work after cancellation', async () => {
    const targets = Array.from({ length: 30 }, (_, i) => ({ ...grbl, id: String(i) }));
    const controller = new AbortController();
    const matrix = vi.spyOn(virtualMachineService, 'matrix').mockRejectedValue(new Error('batch unavailable'));
    const report = await runMatrix({ ...catalog, targets }, controller.signal, (done) => {
      if (done === 12) controller.abort();
    });
    expect(matrix).toHaveBeenCalledExactlyOnceWith(targets.slice(0, 12).map((item) => item.id));
    expect(report.cancelled).toBe(true);
    expect(report.summary).toMatchObject({ checks: 30, standard_passed: 0, synthetic_passed: 0, untested: 30 });
    expect(report.rows).toHaveLength(30);
    expect(report.rows[0].detail).toContain('batch unavailable');
    expect(report.rows.every((item) => item.status === 'untested')).toBe(true);
    expect(report.fault_suites.every((suite) => suite.scenarios.every((item) => item.status === 'untested'))).toBe(true);
    expect(invoke).not.toHaveBeenCalled();
  });
});
