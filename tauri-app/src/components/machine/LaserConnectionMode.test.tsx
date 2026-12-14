import '@testing-library/jest-dom/vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { LaserConnectionMode } from './LaserConnectionMode';
import { useMachineStore } from '../../stores/machineStore';
import {
  remoteStopOffered,
  useRemoteHostStore,
  type RemoteSnapshot,
} from '../../stores/remoteHostStore';
import { makeJobProgress } from '../../test-utils/projectFixtures';
import { chooseOption } from '../../test-utils/selectHelpers';

const idleHost = {
  boot_id: 'boot-1',
  owned: true,
  consumed: false,
  busy: false,
  transfer_id: null,
  profiles: [],
  active_profile_id: null,
  project_name: null,
  machine: { session_state: 'ready' },
  progress: null,
} as unknown as RemoteSnapshot;
const runningHost = {
  ...idleHost,
  progress: makeJobProgress({ state: 'running' }),
} as RemoteSnapshot;

const BLOCKED = 'Finish the job and reconnect before changing the laser connection.';

describe('laser connection mode during a remote host job', () => {
  beforeEach(() => {
    useMachineStore.setState({ sessionState: 'disconnected' });
    useRemoteHostStore.setState({
      enabled: true,
      configured: true,
      online: true,
      busy: false,
      snapshot: idleHost,
    });
  });
  afterEach(cleanup);

  it('allows leaving remote mode while the host is idle', async () => {
    render(<LaserConnectionMode />);
    expect(screen.getByRole('combobox', { name: 'Laser connection' })).toBeEnabled();
    expect(screen.queryByText(BLOCKED)).not.toBeInTheDocument();
    await chooseOption('Laser connection', 'This computer');
    expect(useRemoteHostStore.getState().enabled).toBe(false);
  });

  it('holds remote mode while the host job is running, so Stop keeps reaching the host', () => {
    useRemoteHostStore.setState({ snapshot: runningHost });
    render(<LaserConnectionMode />);
    const select = screen.getByRole('combobox', { name: 'Laser connection' });
    expect(select).toBeDisabled();
    expect(screen.getByText(BLOCKED)).toBeInTheDocument();
    fireEvent.click(select);
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(useRemoteHostStore.getState().enabled).toBe(true);
  });

  it('keeps holding remote mode when the host stops answering mid-job', () => {
    useRemoteHostStore.setState({ snapshot: runningHost, online: false });
    render(<LaserConnectionMode />);
    expect(screen.getByRole('combobox')).toBeDisabled();
    expect(screen.getByText(BLOCKED)).toBeInTheDocument();
  });

  it('holds remote mode while the host reports itself busy', () => {
    useRemoteHostStore.setState({ snapshot: { ...idleHost, busy: true } });
    render(<LaserConnectionMode />);
    expect(screen.getByRole('combobox')).toBeDisabled();
  });
});

describe('toolbar Stop in remote host mode', () => {
  it('is not offered before a host is set up', () => {
    expect(remoteStopOffered(false, null)).toBe(false);
  });

  it('is offered while the host state is not known yet', () => {
    expect(remoteStopOffered(true, null)).toBe(true);
  });

  it('is offered while the host has a machine session or a job', () => {
    expect(remoteStopOffered(true, idleHost)).toBe(true);
    expect(remoteStopOffered(true, runningHost)).toBe(true);
    expect(
      remoteStopOffered(true, {
        ...runningHost,
        machine: { session_state: 'disconnected' },
      } as RemoteSnapshot),
    ).toBe(true);
  });

  it('is hidden only when the host is known to have no machine and no job', () => {
    expect(
      remoteStopOffered(true, {
        ...idleHost,
        machine: { session_state: 'disconnected' },
      } as RemoteSnapshot),
    ).toBe(false);
  });
});
