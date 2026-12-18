import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import i18n from '../../i18n';
import { MACHINE_PROFILES_OPEN_EVENT } from '../../feedbackEvents';
import { useMachineStore } from '../../stores/machineStore';
import { Toast } from './Toast';

const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
});

describe('missing profile recovery', () => {
  const notification = () => ({
    id: 'missing-profile',
    message: i18n.t('errors.no_active_machine_profile'),
    type: 'error' as const,
    createdAt: Date.now(),
  });

  it('opens machine profiles and dismisses the setup error', () => {
    const onOpen = vi.fn();
    const onDismiss = vi.fn();
    window.addEventListener(MACHINE_PROFILES_OPEN_EVENT, onOpen);
    try {
      render(<Toast notification={notification()} onDismiss={onDismiss} />);
      fireEvent.click(screen.getByRole('button', { name: i18n.t('dialog.machine_profile.title') }));
      expect(onOpen).toHaveBeenCalledOnce();
      expect(onDismiss).toHaveBeenCalledWith('missing-profile');
    } finally {
      window.removeEventListener(MACHINE_PROFILES_OPEN_EVENT, onOpen);
    }
  });

  it('keeps an explicit recovery action supplied by the originating control', () => {
    const onAction = vi.fn();
    const onDismiss = vi.fn();
    render(<Toast notification={{ ...notification(), actionLabel: 'Configure', onAction }} onDismiss={onDismiss} />);
    expect(screen.queryByRole('button', { name: i18n.t('dialog.machine_profile.title') })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Configure' }));
    expect(onAction).toHaveBeenCalledOnce();
    expect(onDismiss).toHaveBeenCalledWith('missing-profile');
  });
});

describe('report button', () => {
  const error = (reportable: boolean) => ({
    id: 'n1',
    message: 'Something happened',
    type: 'error' as const,
    createdAt: Date.now(),
    reportable,
  });
  const reportButton = () => screen.queryByRole('button', { name: i18n.t('notifications.report') });

  it('is offered on an error that may be a fault', () => {
    render(<Toast notification={error(true)} onDismiss={vi.fn()} />);
    expect(reportButton()).not.toBeNull();
  });

  it('is not offered on an instruction', () => {
    render(<Toast notification={error(false)} onDismiss={vi.fn()} />);
    expect(reportButton()).toBeNull();
    // The message and its dismiss control are still there.
    expect(screen.getByText('Something happened')).toBeDefined();
    expect(screen.getByRole('button', { name: i18n.t('notifications.dismiss') })).toBeDefined();
  });

  it('is never offered on a message that is not an error', () => {
    render(
      <Toast
        notification={{ ...error(true), type: 'warning' as const, reportable: false }}
        onDismiss={vi.fn()}
      />,
    );
    expect(reportButton()).toBeNull();
  });
});

describe('homing recovery action', () => {
  const readyHomingMachine = (home = vi.fn().mockResolvedValue(undefined)) => {
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: {
        run_state: 'idle',
        machine_position: { x: 0, y: 0, z: 0 },
        work_position: { x: 0, y: 0, z: 0 },
      } as never,
      capabilities: {
        can_home: true,
        can_jog: true,
        can_jog_continuous: true,
        can_unlock: true,
        can_manual_fire: true,
        reports_absolute_position: true,
      } as never,
      controllerSettings: { $22: '1' },
      jobProgress: null,
      profiles: [],
      activeProfileId: null,
      home,
    });
    return home;
  };

  it('offers a Home button on absolute-move homing instructions and starts homing on click', () => {
    const home = readyHomingMachine();
    const onDismiss = vi.fn();
    render(
      <Toast
        notification={{
          id: 'abs-home',
          message: i18n.t('errors.absolute_move_requires_home'),
          type: 'error',
          createdAt: Date.now(),
          reportable: false,
        }}
        onDismiss={onDismiss}
      />,
    );

    expect(screen.queryByRole('button', { name: i18n.t('notifications.report') })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: i18n.t('panels.machine.jog.home') }));
    expect(home).toHaveBeenCalledOnce();
    expect(onDismiss).toHaveBeenCalledWith('abs-home');
  });

  it('hides the Home button when homing is unavailable or rotary mode is active', () => {
    readyHomingMachine();
    useMachineStore.setState({
      profiles: [{ id: 'p1', rotary_enabled: true } as never],
      activeProfileId: 'p1',
    });
    render(
      <Toast
        notification={{
          id: 'rotary-home',
          message: i18n.t('errors.absolute_move_requires_home'),
          type: 'error',
          createdAt: Date.now(),
          reportable: false,
        }}
        onDismiss={vi.fn()}
      />,
    );

    expect(screen.queryByRole('button', { name: i18n.t('panels.machine.jog.home') })).toBeNull();
  });

  it('hides the Home button when GRBL reports homing disabled ($22=0)', () => {
    readyHomingMachine();
    useMachineStore.setState({
      controllerSettings: { $22: '0' },
    });
    render(
      <Toast
        notification={{
          id: 'grbl-no-home',
          message: i18n.t('errors.absolute_move_requires_home'),
          type: 'error',
          createdAt: Date.now(),
          reportable: false,
        }}
        onDismiss={vi.fn()}
      />,
    );

    expect(screen.queryByRole('button', { name: i18n.t('panels.machine.jog.home') })).toBeNull();
  });
});

