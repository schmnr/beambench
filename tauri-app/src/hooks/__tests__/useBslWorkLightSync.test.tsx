import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import { useBslWorkLightSync } from '../useBslWorkLightSync';
import { BslWorkLight } from '../../components/machine/BslWorkLight';
import { resetBslWorkLightSync, saveBslWorkLightState } from '../../services/bslWorkLight';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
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
});
