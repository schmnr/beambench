import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from '../../../i18n';
import { useMachineStore } from '../../../stores/machineStore';
import type { MachineProfile } from '../../../types/machine';
import { ManualSerialConnection } from '../ManualSerialConnection';

const initialState = useMachineStore.getState();

function profile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    ...(useMachineStore.getState().profiles[0] ?? {}),
    id: 'p1',
    name: 'Shop laser',
    s_value_max: 255,
    ...overrides,
  } as MachineProfile;
}

function renderSection(portName = 'COM7', baudRate = 57600) {
  render(<ManualSerialConnection portName={portName} baudRate={baudRate} disabled={false} />);
  // The section is collapsed until the user opens it.
  fireEvent.click(screen.getByText(i18n.t('controller_choice.manual.title')));
}

const connectButton = () =>
  screen.getByRole('button', { name: i18n.t('controller_choice.manual.connect') }) as HTMLButtonElement;

describe('manual serial connection', () => {
  const connectManually = vi.fn().mockResolvedValue(undefined);

  beforeEach(() => {
    connectManually.mockClear();
    useMachineStore.setState({
      profiles: [profile()],
      activeProfileId: 'p1',
      connectManually,
    });
  });

  afterEach(() => {
    cleanup();
    useMachineStore.setState(initialState, true);
  });

  it('connects only after the controller type and the power scale are both chosen', () => {
    renderSection();
    expect(connectButton().disabled).toBe(true);

    fireEvent.click(screen.getByRole('radio', { name: i18n.t('controller_choice.manual.controller_grbl') }));
    expect(connectButton().disabled).toBe(true);

    fireEvent.click(
      screen.getByRole('checkbox', {
        name: i18n.t('controller_choice.manual.power_confirm', { max: 255, profile: 'Shop laser' }),
      }),
    );
    expect(connectButton().disabled).toBe(false);

    fireEvent.click(connectButton());
    expect(connectManually).toHaveBeenCalledWith('COM7', 57600, 255);
  });

  it('starts with nothing chosen', () => {
    renderSection();
    expect(
      (screen.getByRole('radio', { name: i18n.t('controller_choice.manual.controller_grbl') }) as HTMLInputElement).checked,
    ).toBe(false);
    expect((screen.getAllByRole('checkbox')[0] as HTMLInputElement).checked).toBe(false);
  });

  it('asks for the confirmation again when the profile power scale changes', () => {
    renderSection();
    fireEvent.click(screen.getByRole('radio', { name: i18n.t('controller_choice.manual.controller_grbl') }));
    fireEvent.click(screen.getAllByRole('checkbox')[0]);
    expect(connectButton().disabled).toBe(false);

    act(() => {
      useMachineStore.setState({ profiles: [profile({ s_value_max: 1000 })] });
    });

    expect(connectButton().disabled).toBe(true);
    expect((screen.getAllByRole('checkbox')[0] as HTMLInputElement).checked).toBe(false);
  });

  it('cannot connect without a machine profile or a port', () => {
    useMachineStore.setState({ activeProfileId: null });
    renderSection();
    expect(screen.getByText(i18n.t('controller_choice.manual.needs_profile'))).toBeDefined();
    expect(connectButton().disabled).toBe(true);
    cleanup();

    useMachineStore.setState({ activeProfileId: 'p1' });
    renderSection('');
    fireEvent.click(screen.getByRole('radio', { name: i18n.t('controller_choice.manual.controller_grbl') }));
    fireEvent.click(screen.getAllByRole('checkbox')[0]);
    expect(connectButton().disabled).toBe(true);
  });
});
