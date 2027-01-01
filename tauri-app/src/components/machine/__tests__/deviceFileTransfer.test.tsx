import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ask } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';
import { LumosMonitor, useLumos, type LumosView } from '../LumosMonitor';
import { DeviceFileTransfer } from '../DeviceFileTransfer';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: vi.fn() }));
vi.mock('../../../stores/remoteHostStore', () => ({ useRemoteHostStore: Object.assign(() => false, {getState: () => ({enabled: false})}) }));

afterEach(() => {
  cleanup();
  useLumos.setState({ view: null, notice: undefined });
  vi.resetAllMocks();
});

function renderTransfer(preset_id: string) {
  render(<DeviceFileTransfer
    profile={makeMachineProfile({ preset_id, bed_width_mm: 400, bed_height_mm: 300 })}
    projectId="test"
    options={{ cut_selected_graphics: false, use_selection_origin: false, selected_object_ids: [] }}
  />);
  fireEvent.click(screen.getByText(/Lumos Wi-Fi|TopWisdom USB/));
}

it('refuses to confirm USB jobs without valid bed coordinates', async () => {
  vi.mocked(invoke).mockResolvedValue({ bytes: 256, revision: 'draft', bounds_mm: [20, 20, 401, 30] });
  renderTransfer('monport_reno45_pro');
  fireEvent.click(screen.getByRole('button', { name: 'Send job file' }));
  expect((await screen.findByRole('status')).textContent).toContain('No valid placement');
  expect(ask).not.toHaveBeenCalled();
  expect(invoke).toHaveBeenCalledOnce();
});

it('only prepares the USB file when the operator cancels', async () => {
  vi.mocked(invoke).mockResolvedValue({ bytes: 256, revision: 'draft', bounds_mm: [20, 20, 60, 50] });
  vi.mocked(ask).mockResolvedValue(false);
  renderTransfer('monport_reno45_pro');
  fireEvent.click(screen.getByRole('button', {name: 'Send job file'}));
  await waitFor(() => expect(ask).toHaveBeenCalledOnce());
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke).toHaveBeenCalledWith('send_device_file', { request: expect.objectContaining({ reviewed: null, address: null }) });
});

it('keeps the reviewed USB placement visible for comparison at the panel', async () => {
  vi.mocked(invoke).mockResolvedValue({ bytes: 256, revision: 'file', bounds_mm: [340, 20, 380, 50] });
  vi.mocked(ask).mockResolvedValue(true);
  renderTransfer('monport_reno45_pro');
  fireEvent.click(screen.getByRole('button', { name: 'Send job file' }));
  const message = (await screen.findByRole('status')).textContent;
  expect(ask).toHaveBeenCalledWith(expect.stringContaining('X 340.000 – 380.000'), expect.anything());
  expect(message).toContain('X 340.000 – 380.000');
  expect(message).toContain('Y 20.000 – 50.000');
  expect(message).toContain('40.000 × 30.000 mm');
  expect(message).toContain('File acceptance is unconfirmed');
  expect(invoke).toHaveBeenCalledTimes(2);
});

it('includes the reviewed revision and destination only after confirming the head', async () => {
  vi.mocked(invoke).mockResolvedValue({ bytes: 512, revision: 'reviewed-job', bounds_mm: [20, 20, 60, 50] });
  vi.mocked(ask).mockResolvedValue(true);
  renderTransfer('wecreat_lumos_fiber_50w');
  const address = '192.168.1.9';
  fireEvent.change(screen.getByRole('textbox'), { target: { value: address } });
  fireEvent.click(screen.getByRole('button', {name: 'Send job file'}));
  await screen.findByRole('status');
  expect(ask).toHaveBeenCalledWith(expect.stringContaining('50 W fiber'), expect.anything());
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(invoke).toHaveBeenLastCalledWith('send_device_file', { request: expect.objectContaining({ reviewed: 'reviewed-job', address }) });
});


const monitor: LumosView = {
  token: 'ticket', address: '192.168.0.7', confirmed: true, controls: true,
  fiber: true, frame: false, started: false, phase: 'waiting',
};

it('reviews the exact fiber frame before starting, then stops the preview only', async () => {
  vi.mocked(invoke)
    .mockResolvedValueOnce({ bytes: 110, revision: 'frame', bounds_mm: [2, 4, 80, 88] })
    .mockResolvedValueOnce({ bytes: 110, monitor: { ...monitor, frame: true, phase: 'framing' } })
    .mockResolvedValueOnce({ ...monitor, frame: true, phase: 'stopped' });
  vi.mocked(ask).mockResolvedValue(true);
  render(<LumosMonitor />);
  renderTransfer('wecreat_lumos_fiber_50w');
  fireEvent.change(screen.getByRole('textbox'), {target:{value:monitor.address}});
  fireEvent.click(screen.getByText(/Frame bounds/));
  await screen.findByText('Framing');
  expect(ask).toHaveBeenCalledWith(expect.stringContaining('X 2.000 – 80.000'), expect.anything());
  expect(invoke).toHaveBeenNthCalledWith(2,'send_device_file',{request:expect.objectContaining({frame:true,reviewed:'frame'})});
  fireEvent.click(screen.getByText('Stop'));
  await screen.findByText('Stopped');
  expect(invoke).toHaveBeenLastCalledWith('lumos_monitor',{request:{token:'ticket',action:'stop'}});
});

it('keeps diode transfer experimental and does not offer fiber framing', async () => {
  renderTransfer('wecreat_lumos_diode_10w');
  expect(screen.getByText(/Wi-Fi \(Experimental\)/)).toBeTruthy();
  expect(screen.queryByText(/Frame bounds/)).toBeNull();
  vi.mocked(invoke).mockResolvedValue({ bytes: 256, revision: 'diode', bounds_mm: [20, 20, 60, 50] });
  vi.mocked(ask).mockResolvedValue(false);
  fireEvent.change(screen.getByRole('textbox'), { target: { value: '192.168.1.9' } });
  fireEvent.click(screen.getByRole('button', { name: 'Send job file' }));
  await waitFor(() => expect(ask).toHaveBeenCalledWith(expect.stringContaining('10 W diode'), expect.anything()));
  expect(invoke).toHaveBeenCalledOnce();
});

it('shows a pending file without offering software start or cancellation', async () => {
  useLumos.setState({view:monitor});
  vi.mocked(ask).mockResolvedValue(false);
  render(<LumosMonitor />);
  expect(screen.getByText(/physical start button/)).toBeTruthy();
  expect(screen.queryByText(/^(Resume|Stop)$/)).toBeNull();
  fireEvent.click(screen.getByText('Close monitor'));
  await waitFor(() => expect(ask).toHaveBeenCalledOnce());
  expect(invoke).not.toHaveBeenCalled();
});

it('only offers resume after an observed run and operator confirmation',async()=>{
  useLumos.setState({view:{...monitor,phase:'paused',started:true}});
  vi.mocked(ask).mockResolvedValue(true);
  vi.mocked(invoke).mockRejectedValue(new Error('Connection lost'));
  render(<LumosMonitor />);
  fireEvent.click(screen.getByText('Resume'));
  await screen.findByRole('alert');
  expect(invoke).toHaveBeenCalledWith('lumos_monitor',{request:{token:'ticket',action:'resume'}});
  expect(screen.queryByText('Resume')).toBeNull();
  expect(screen.getByText('Stop')).toBeTruthy();
});

it('disables remote commands for anonymous controllers',()=>{
  useLumos.setState({view:{...monitor,phase:'running',controls:false}});
  render(<LumosMonitor />);
  expect(screen.queryByText(/^(Pause|Stop)$/)).toBeNull();
  expect(screen.getByText(/No unique device ID/)).toBeTruthy();
});

it('reports a mismatched TopWisdom bed without staging any job', async () => {
  vi.mocked(invoke).mockResolvedValue({width_mm: 41, height_mm: 31, x_mm: 99, y_mm: 10});
  renderTransfer('monport_reno65_pro');
  fireEvent.click(screen.getByText('Read bed and head position'));
  expect((await screen.findByRole('status')).textContent).toContain('Check the selected profile');
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke).toHaveBeenCalledWith('read_topwisdom_usb');
});

it('can stop during a pause request and ignores the older response', async () => {
  useLumos.setState({ view: { ...monitor, phase: 'running', started: true } });
  let paused!: (value: LumosView) => void;
  vi.mocked(invoke)
    .mockImplementationOnce(() => new Promise<LumosView>((resolve) => { paused = resolve; }))
    .mockResolvedValueOnce({ ...monitor, phase: 'stopped' });
  render(<LumosMonitor />);
  fireEvent.click(screen.getByText('Pause'));
  fireEvent.click(screen.getByText('Stop'));
  await screen.findByText('Stopped');
  paused({ ...monitor, phase: 'paused', started: true });
  await waitFor(() => expect(useLumos.getState().view?.phase).toBe('stopped'));
  expect(invoke).toHaveBeenLastCalledWith('lumos_monitor', { request: { token: 'ticket', action: 'stop' } });
});

it.each([true, false])('keeps an uncertain receipt visible until release (stored warning %s)', async (stored) => {
  const transfer_error = 'Device changed during upload.';
  vi.mocked(invoke)
    .mockResolvedValueOnce({ bytes: 100, revision: 'draft', bounds_mm: [20, 20, 60, 50] })
    .mockRejectedValueOnce(transfer_error)
    .mockResolvedValueOnce({ ...monitor, phase: 'uncertain', confirmed: false, transfer_error: stored ? transfer_error : null })
    .mockResolvedValueOnce(null);
  vi.mocked(ask).mockResolvedValue(true);
  render(<LumosMonitor />);
  renderTransfer('wecreat_lumos_fiber_50w');
  fireEvent.change(screen.getByRole('textbox'), { target: { value: monitor.address } });
  fireEvent.click(screen.getByText('Send job file'));
  await screen.findByText(transfer_error);
  expect(screen.queryByText('Send job file')).toBeNull();
  fireEvent.click(screen.getByText('Close monitor'));
  await screen.findByText('Send job file');
  expect(screen.queryByText(transfer_error)).toBeNull();
  expect(invoke).toHaveBeenLastCalledWith('lumos_monitor', { request: { token: 'ticket', action: 'release_after_check' } });
});

it('requires a separate confirmation before a rear-right move and never sends a job', async () => {
  renderTransfer('monport_reno45_pro');
  const move = screen.getByRole('button', {name: /Move to rear-right/});
  vi.mocked(ask).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  fireEvent.click(move);
  await waitFor(() => expect(move.hasAttribute('disabled')).toBe(false));
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.click(move);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('topwisdom_panel_control',
    expect.objectContaining({action: 'confirmed_zero'})));
  expect(invoke).toHaveBeenCalledOnce();
});

it('requests stop directly and does not offer unverified motion on a Reno65', async () => {
  renderTransfer('monport_reno65_pro');
  expect(screen.queryByRole('button', {name: /Move to rear-right/})).toBeNull();
  fireEvent.click(screen.getByRole('button', {name: /Request USB stop/}));
  expect(ask).not.toHaveBeenCalled();
  expect(invoke).toHaveBeenCalledWith('topwisdom_panel_control', expect.objectContaining({action: 'stop'}));
  expect((await screen.findByRole('status')).textContent).toContain('Verify');
});

it('checks rear-right USB placement against the head without staging or moving', async () => {
  vi.mocked(invoke).mockResolvedValueOnce({ bytes: 160, revision: 'draft', bounds_mm: [80, 10, 110, 25] })
    .mockResolvedValueOnce({ width_mm: 400, height_mm: 300, x_mm: 95, y_mm: 15 });
  renderTransfer('monport_reno45_pro');
  fireEvent.click(screen.getByText('Check USB job placement without sending'));
  expect((await screen.findByRole('status')).textContent).toContain('X 80.000 – 110.000');
  expect(screen.getByText(/● X 95/)).toBeTruthy();
  expect(document.querySelector('svg rect:nth-of-type(2)')?.getAttribute('x')).toBe('290');
  expect(document.querySelector('svg circle')?.getAttribute('cx')).toBe('305');
  expect(invoke).toHaveBeenCalledWith('send_device_file', { request: expect.objectContaining({ reviewed: null }) });
  expect(invoke).toHaveBeenCalledWith('read_topwisdom_usb');
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(ask).not.toHaveBeenCalled();
});

it('does not draw a USB preview for the wrong controller travel', async () => {
  vi.mocked(invoke).mockResolvedValueOnce({ bytes: 160, revision: 'draft', bounds_mm: [80, 10, 110, 25] })
    .mockResolvedValueOnce({ width_mm: 600, height_mm: 400, x_mm: 95, y_mm: 15 });
  renderTransfer('monport_reno45_pro');
  fireEvent.click(screen.getByText('Check USB job placement without sending'));
  expect((await screen.findByRole('status')).textContent).toContain('Check the selected profile');
  expect(screen.queryByText(/● X/)).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(ask).not.toHaveBeenCalled();
});

it('discards an unfinished placement check when the project is edited', async () => {
  let finish!: () => void;
  vi.mocked(invoke).mockResolvedValueOnce({ bytes: 160, revision: 'draft', bounds_mm: [80, 10, 110, 25] })
    .mockReturnValueOnce(new Promise(resolve => {
      finish = () => resolve({ width_mm: 400, height_mm: 300, x_mm: 95, y_mm: 15 });
    }));
  const profile = makeMachineProfile({ preset_id: 'monport_reno45_pro', bed_width_mm: 400, bed_height_mm: 300 });
  const panel = (stamp: string) => <DeviceFileTransfer profile={profile} projectId="test" projectModifiedAt={stamp}
    options={{ cut_selected_graphics: false, use_selection_origin: false, selected_object_ids: [] }} />;
  const view = render(panel('a'));
  fireEvent.click(screen.getByText(/TopWisdom USB/));
  fireEvent.click(screen.getByText('Check USB job placement without sending'));
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(2));
  view.rerender(panel('b'));
  await act(async () => finish());
  expect(screen.queryByText(/● X/)).toBeNull();
  expect(ask).not.toHaveBeenCalled();
});
