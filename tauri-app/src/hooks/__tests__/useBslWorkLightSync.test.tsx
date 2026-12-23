import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import { useBslWorkLightSync } from '../useBslWorkLightSync';
import { BslWorkLight } from '../../components/machine/BslWorkLight';
import { resetBslWorkLightSync, saveBslWorkLightState } from '../../services/bslWorkLight';
import { LASER_CATALOG_UPDATED } from '../../services/laserCatalog';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { makeMachineProfile } from '../../test-utils/projectFixtures';
import '../../i18n';

const initialMachineState = useMachineStore.getState();
const initialRemoteState = useRemoteHostStore.getState();

function Host({ showRunPanel = false }: { showRunPanel?: boolean }) {
  useBslWorkLightSync();
  return showRunPanel ? <BslWorkLight profileId="g3" connected ready adjustable syncOnConnect /> : null;
}

function setG3Profile(overrides: Record<string, unknown> = {}) {
  useMachineStore.setState({
    activeProfileId: 'g3',
    runtimeControllerModel: 'bsl',
    connectionPreview: false,
    profiles: [
      makeMachineProfile({
        id: 'g3',
        firmware_type: 'bsl',
        galvo: {
          field_width_mm: 110,
          field_height_mm: 110,
          sources: [],
          g3_source_selector: true,
          ...overrides,
        } as never,
      }),
    ],
  });
}

describe('useBslWorkLightSync', () => {
  beforeEach(() => {
    localStorage.clear();
    resetBslWorkLightSync();
    useMachineStore.setState(initialMachineState, true);
    useRemoteHostStore.setState(initialRemoteState, true);
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    localStorage.clear();
    resetBslWorkLightSync();
    useMachineStore.setState(initialMachineState, true);
    useRemoteHostStore.setState(initialRemoteState, true);
  });

  it('syncs immediately on connect in Design mode without re-sending when switching to Run mode', async () => {
    vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
    vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
    const send = vi.spyOn(machineService, 'setBslWorkLight').mockResolvedValue(undefined);

    saveBslWorkLightState({ on: true, brightness: 44 }, 'g3');
    setG3Profile();
    useMachineStore.setState({ sessionState: 'disconnected' });

    const view = render(<Host showRunPanel={false} />);
    expect(send).not.toHaveBeenCalled();

    // Connects while still in Design mode -> light syncs right away.
    act(() => useMachineStore.setState({ sessionState: 'ready' }));
    await waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith('level40'));

    // Switching into Run mode mounts BslWorkLight -> switch matches and nothing extra is sent.
    view.rerender(<Host showRunPanel />);
    const toggle = await screen.findByRole('switch', { name: 'Camera work light' });
    expect(toggle.getAttribute('aria-checked')).toBe('true');
    expect(send).toHaveBeenCalledTimes(1);

    // Disconnecting and reconnecting syncs again.
    act(() => useMachineStore.setState({ sessionState: 'disconnected' }));
    act(() => useMachineStore.setState({ sessionState: 'ready' }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    expect(send).toHaveBeenLastCalledWith('level40');
  });

  it.each(['uv', 'co2'])('does not sync the work light on BSL %s even with a saved G3 selector', async (kind) => {
    const status = vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
    vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
    const send = vi.spyOn(machineService, 'setBslWorkLight').mockResolvedValue(undefined);
    saveBslWorkLightState({ on: true, brightness: 44 }, 'g3');
    setG3Profile({ sources: [{ kind }] });
    useMachineStore.setState({ sessionState: 'ready' });
    await act(async () => { render(<Host />); });
    expect(status).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
  });

  it('checks imported sources against the current catalog before syncing', async () => {
    const status = vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
    vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
    const send = vi.spyOn(machineService, 'setBslWorkLight').mockResolvedValue(undefined);
    const presets = vi.spyOn(machineService, 'getMachineProfilePresets').mockResolvedValue([{
      id: 'new_bsl', firmware_type: 'bsl', source_capabilities: { source_kind: 'uv' },
    } as never]);
    setG3Profile({ sources: [{ kind: 'fiber' }] });
    const profile = useMachineStore.getState().profiles[0];
    useMachineStore.setState({ sessionState: 'ready', profiles: [{ ...profile, preset_id: 'new_bsl' }] });
    await act(async () => { render(<Host />); });
    expect(presets).toHaveBeenCalledOnce();
    expect(status).not.toHaveBeenCalled();
    expect(send).not.toHaveBeenCalled();
    presets.mockResolvedValue([{
      id: 'new_bsl', firmware_type: 'bsl', source_capabilities: { source_kind: 'fiber' },
    } as never]);
    await act(async () => { window.dispatchEvent(new Event(LASER_CATALOG_UPDATED)); });
    expect(status).toHaveBeenCalledOnce();
  });

  it('does not auto-sync for other BSL machines, remote hosts, preview sessions, or busy machines', async () => {
    vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
    vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
    const send = vi.spyOn(machineService, 'setBslWorkLight').mockResolvedValue(undefined);

    // Non-G3 BSL machine
    setG3Profile({ other_bsl_machine: true });
    useMachineStore.setState({ sessionState: 'ready' });
    render(<Host />);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(send).not.toHaveBeenCalled();

    // Busy session
    act(() => {
      useMachineStore.setState({ sessionState: 'running' });
      setG3Profile();
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(send).not.toHaveBeenCalled();

    // Remote host enabled
    act(() => {
      useRemoteHostStore.setState({ enabled: true });
      useMachineStore.setState({ sessionState: 'ready' });
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(send).not.toHaveBeenCalled();

    // Connection preview
    act(() => {
      useMachineStore.setState({ connectionPreview: true, sessionState: 'ready' });
      useRemoteHostStore.setState({ enabled: false });
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(send).not.toHaveBeenCalled();
  });

  it('surfaces sync errors via notifications and retries instead of marking synced prematurely', async () => {
    useNotificationStore.setState({ notifications: [] });
    vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
    vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
    const send = vi.spyOn(machineService, 'setBslWorkLight')
      .mockRejectedValueOnce(new Error('USB endpoint stalled'))
      .mockResolvedValueOnce(undefined);

    saveBslWorkLightState({ on: true, brightness: 44 }, 'g3');
    setG3Profile();
    useMachineStore.setState({ sessionState: 'ready' });

    render(<Host showRunPanel={false} />);
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    await waitFor(() => {
      const notes = useNotificationStore.getState().notifications;
      expect(notes.some((n) => n.type === 'error' && n.message.includes('USB endpoint stalled'))).toBe(true);
    });

    // Because the first sync failed, becoming ready again retries and succeeds.
    act(() => useMachineStore.setState({ sessionState: 'running' }));
    act(() => useMachineStore.setState({ sessionState: 'ready' }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    expect(send).toHaveBeenLastCalledWith('level40');
  });

  it('prevents an outstanding command from an earlier connection from skipping or cancelling a reconnect sync', async () => {
    vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
    vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
    let resolveOld!: () => void;
    let rejectOld2!: (err: unknown) => void;
    const send = vi.spyOn(machineService, 'setBslWorkLight')
      .mockImplementationOnce(() => new Promise<void>((resolve) => { resolveOld = resolve; }))
      .mockResolvedValueOnce(undefined)
      .mockImplementationOnce(() => new Promise<void>((_resolve, reject) => { rejectOld2 = reject; }))
      .mockResolvedValueOnce(undefined);

    saveBslWorkLightState({ on: true, brightness: 44 }, 'g3');
    setG3Profile();
    useMachineStore.setState({ sessionState: 'ready' });

    render(<Host showRunPanel={false} />);
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));

    // Disconnect and reconnect while Connection 1's command is still in flight.
    act(() => useMachineStore.setState({ sessionState: 'disconnected' }));
    act(() => useMachineStore.setState({ sessionState: 'ready' }));

    // Let Connection 1's stale command resolve: Connection 2's sync MUST still run.
    await act(async () => {
      resolveOld();
      await Promise.resolve();
    });
    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    expect(send).toHaveBeenLastCalledWith('level40');

    // Now test the rejection case: Connection 3 starts a slow command, disconnects/reconnects to
    // Connection 4, and Connection 3's command rejects — Connection 4's sync must still execute.
    act(() => useMachineStore.setState({ sessionState: 'disconnected' }));
    act(() => useMachineStore.setState({ sessionState: 'ready' }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(3));

    act(() => useMachineStore.setState({ sessionState: 'disconnected' }));
    act(() => useMachineStore.setState({ sessionState: 'ready' }));

    await act(async () => {
      rejectOld2(new Error('stale disconnect error'));
      await Promise.resolve();
    });
    await waitFor(() => expect(send).toHaveBeenCalledTimes(4));
    expect(send).toHaveBeenLastCalledWith('level40');
  });
});
