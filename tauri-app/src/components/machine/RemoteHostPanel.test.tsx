import '@testing-library/jest-dom/vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useProjectStore } from '../../stores/projectStore';
import { RemoteHostPanel } from './RemoteHostPanel';
import { remoteHostService } from '../../services/remoteHostService';
import {
  useRemoteHostStore,
  type RemoteReview,
  type RemoteSnapshot,
} from '../../stores/remoteHostStore';
import { makeJobProgress, makeMachineProfile, makeProject } from '../../test-utils/projectFixtures';
import { chooseOptionByValue } from '../../test-utils/selectHelpers';
import { JOB_STATE_FILL_CLASSES, STATE_TONE_DOT_CLASS, STATE_TONE_TEXT_CLASS } from './stateColors';

vi.mock('../../services/remoteHostService', () => ({
  remoteHostService: {
    request: vi.fn(),
    status: vi.fn(),
    settings: vi.fn(),
    review: vi.fn(),
    configure: vi.fn(),
    prepare: vi.fn(),
  },
}));
vi.mock('../dialogs/PreviewWindow', () => ({ PreviewWindow: () => <div /> }));
const profile = makeMachineProfile();
const snapshot = {
  boot_id: 'boot-1',
  owned: true,
  consumed: false,
  busy: false,
  transfer_id: 'transfer-1',
  profiles: [profile],
  active_profile_id: profile.id,
  project_name: 'Host copy',
  machine: { session_state: 'ready' },
  progress: null,
} as RemoteSnapshot;
const review = {
  transfer_id: 'transfer-1',
  project_name: 'Host copy',
  preflight: { outcome: 'pass', checks: [], advisories: [] },
  layers: [],
  workspace: makeProject().workspace,
} as unknown as RemoteReview;

const initialProjectState = useProjectStore.getState();

describe('remote host controls', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useRemoteHostStore.setState({
      enabled: true,
      configured: true,
      url: 'http://host:5900',
      online: true,
      snapshot,
      review,
      busy: false,
      error: null,
    });
    vi.mocked(remoteHostService.status).mockResolvedValue({ ...snapshot, consumed: true });
    vi.mocked(remoteHostService.request).mockResolvedValue({});
  });
  afterEach(() => {
    cleanup();
    useRemoteHostStore.setState({ enabled: false });
    useProjectStore.setState(initialProjectState, true);
  });
  it('retires the remote review when the local guide is cleared', () => {
    const setOriginGuide = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({start_from: 'user_origin', origin_guide: 'missing-guide'}),
      setOriginGuide,
    });
    useRemoteHostStore.setState({review});
    render(<RemoteHostPanel />);
    fireEvent.click(screen.getByRole('checkbox', {name: 'Use selected guide as the origin reference'}));
    expect(setOriginGuide).toHaveBeenCalledWith(null);
    expect(useRemoteHostStore.getState().review).toBeNull();
  });

  it('edits laptop placement and captures user origin from the host before transfer', async () => {
    const setStartFrom = vi.fn().mockResolvedValue(undefined);
    const setJobOrigin = vi.fn().mockResolvedValue(undefined);
    const setUserOrigin = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({ start_from: 'user_origin', user_origin: null }),
      setStartFrom,
      setJobOrigin,
      setUserOrigin,
    });
    vi.mocked(remoteHostService.request).mockResolvedValue({ position: [12, 34] });
    render(<RemoteHostPanel />);
    await chooseOptionByValue('Start From', 'current_position');
    expect(setStartFrom).toHaveBeenCalledWith('current_position');
    await chooseOptionByValue('Job Origin', 'center');
    expect(setJobOrigin).toHaveBeenCalledWith('center');
    fireEvent.click(screen.getByRole('button', { name: 'Set here' }));
    await waitFor(() => expect(setUserOrigin).toHaveBeenCalledWith(12, 34));
    expect(remoteHostService.request).toHaveBeenCalledWith('remote/origin', {});
    await waitFor(() => expect(useRemoteHostStore.getState().busy).toBe(false));
  });

  it('requires both confirmations and sends one explicit start', async () => {
    render(<RemoteHostPanel />);
    const start = screen.getByRole('button', { name: 'Start on host' });
    expect(start).toBeDisabled();
    fireEvent.click(
      screen.getByRole('checkbox', { name: 'I confirm the laser area is clear for motion.' }),
    );
    expect(start).toBeDisabled();
    fireEvent.click(
      screen.getByRole('checkbox', {
        name: 'I confirm the laser can fire and someone is attending the machine.',
      }),
    );
    fireEvent.click(start);
    fireEvent.click(start);
    await waitFor(() => expect(remoteHostService.request).toHaveBeenCalledTimes(1));
    expect(remoteHostService.request).toHaveBeenCalledWith(
      'remote/start',
      expect.objectContaining({
        transfer_id: 'transfer-1',
        confirm_motion: true,
        confirm_laser_on: true,
      }),
    );
    await waitFor(() => expect(useRemoteHostStore.getState().busy).toBe(false));
    expect(start).toBeDisabled();
  });
  it('disables start on stale state while keeping emergency stop available during pending work', async () => {
    useRemoteHostStore.setState({
      online: false,
      busy: true,
      snapshot: { ...snapshot, progress: makeJobProgress({ state: 'running' }) },
    });
    render(<RemoteHostPanel />);
    expect(screen.getByText(/Host state unknown/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start on host' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Stop host laser' }));
    await waitFor(() =>
      expect(remoteHostService.request).toHaveBeenCalledWith('machine/emergency-stop', {}),
    );
  });

  it('shows the host machine state, in the alarm colour when the host is in alarm', () => {
    useRemoteHostStore.setState({ snapshot: { ...snapshot, machine: { session_state: 'alarm' } } as RemoteSnapshot });
    render(<RemoteHostPanel />);
    const row = screen.getByTestId('remote-connection-state');
    const label = within(row).getByText('Alarm');
    expect(label.className).toContain(STATE_TONE_TEXT_CLASS.alarm);
    expect(row.querySelector('[aria-hidden="true"]')?.className).toContain(STATE_TONE_DOT_CLASS.alarm);
  });

  it('shows the ready host state in the plain text colour', () => {
    render(<RemoteHostPanel />);
    const label = within(screen.getByTestId('remote-connection-state')).getByText('Connected');
    expect(label.className).toContain('text-bb-text');
    expect(label.className).not.toContain(STATE_TONE_TEXT_CLASS.alarm);
  });

  it('shows no host state while the host is offline, even with a last snapshot', () => {
    useRemoteHostStore.setState({
      online: false,
      snapshot: { ...snapshot, machine: { session_state: 'alarm' } } as RemoteSnapshot,
    });
    render(<RemoteHostPanel />);
    expect(screen.queryByTestId('remote-connection-state')).toBeNull();
    expect(screen.getByText(/Host state unknown/)).toBeInTheDocument();
  });

  it('shows no host state without a snapshot', () => {
    useRemoteHostStore.setState({ snapshot: null });
    render(<RemoteHostPanel />);
    expect(screen.queryByTestId('remote-connection-state')).toBeNull();
    expect(screen.getByRole('button', { name: 'Stop host laser' })).toBeInTheDocument();
  });
  it('fills the remote progress bar in the paused colour while the host job is paused', () => {
    useRemoteHostStore.setState({
      snapshot: {
        ...snapshot,
        progress: makeJobProgress({ state: 'paused', total_lines: 10, acknowledged_lines: 4 }),
      },
    });
    render(<RemoteHostPanel />);
    const fill = screen.getByRole('progressbar').firstElementChild as HTMLElement;
    expect(fill.className).toContain(JOB_STATE_FILL_CLASSES.paused);
    expect(fill.className).not.toContain(JOB_STATE_FILL_CLASSES.running);
  });

  it('fills the remote progress bar in the running colour while the host job runs', () => {
    useRemoteHostStore.setState({
      snapshot: {
        ...snapshot,
        progress: makeJobProgress({ state: 'running', total_lines: 10, acknowledged_lines: 4 }),
      },
    });
    render(<RemoteHostPanel />);
    const fill = screen.getByRole('progressbar').firstElementChild as HTMLElement;
    expect(fill.className).toContain(JOB_STATE_FILL_CLASSES.running);
  });

  it('an emptied baud rate reads 0 and blocks Connect, as before; a typed one is sent', async () => {
    vi.mocked(remoteHostService.request).mockImplementation(async (path: string) =>
      path === 'machine/ports' ? { ports: [{ port_name: 'COM3' }] } : {});
    render(<RemoteHostPanel />);
    fireEvent.click(screen.getByRole('checkbox', { name: 'I confirm the laser area is clear for motion.' }));
    fireEvent.click(screen.getByRole('button', { name: 'Refresh ports', hidden: true }));
    await waitFor(() => expect(useRemoteHostStore.getState().busy).toBe(false));
    await chooseOptionByValue('Host USB port', 'COM3');
    const connect = screen.getByRole('button', { name: 'Connect host laser', hidden: true });
    const baud = screen.getByRole('spinbutton', { name: 'Baud rate', hidden: true });
    expect(connect).toBeEnabled();

    fireEvent.change(baud, { target: { value: '' } });
    expect(baud).toHaveValue(0);
    expect(connect).toBeDisabled();
    fireEvent.click(connect);
    expect(remoteHostService.request).not.toHaveBeenCalledWith('remote/connect', expect.anything());

    fireEvent.change(baud, { target: { value: '250000' } });
    fireEvent.click(connect);
    await waitFor(() => expect(remoteHostService.request).toHaveBeenCalledWith(
      'remote/connect',
      expect.objectContaining({ port: 'COM3', baud_rate: 250000 }),
    ));
    await waitFor(() => expect(useRemoteHostStore.getState().busy).toBe(false));
  });

  it('opens the laser setup disclosure holding Unlock when the host is in alarm', () => {
    useRemoteHostStore.setState({ snapshot: { ...snapshot, machine: { session_state: 'alarm' } } as RemoteSnapshot });
    render(<RemoteHostPanel />);
    const unlock = screen.getByRole('button', { name: 'Unlock host laser' });
    expect(unlock.closest('details')).toHaveAttribute('open');
  });

  it('keeps the laser setup disclosure closed while the host is ready', () => {
    render(<RemoteHostPanel />);
    const unlock = screen.getByRole('button', { name: 'Unlock host laser', hidden: true });
    expect(unlock.closest('details')).not.toHaveAttribute('open');
  });
});
