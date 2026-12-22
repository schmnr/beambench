import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { I18nextProvider } from 'react-i18next';
import i18n from '../../../i18n';
import { SubLayerStack } from '../../properties/SubLayerStack';
import { RotaryQuickControl } from '../RotaryQuickControl';
import { ZAxisFields } from '../ZAxisFields';
import { LaserPanel } from '../LaserPanel';
import { DeviceSettingsDialog } from '../../dialogs/DeviceSettingsDialog';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore, DEFAULT_JOB_OPTIONS } from '../../../stores/uiStore';
import { machineService } from '../../../services/machineService';
import {
  makeAppSettings,
  makeLayer,
  makeMachineProfile,
  makeProject,
} from '../../../test-utils/projectFixtures';
import { defaultVectorSettings } from '../../../types/cutEntryDefaults';
import type { MachineProfile } from '../../../types/machine';
import { machineCapabilities } from '../../../utils/machineCapabilities';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue(null),
  convertFileSrc: (p: string) => p,
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  act(() => {
    useMachineStore.setState({
      profiles: [],
      activeProfileId: null,
      sessionState: 'disconnected',
      runtimeControllerModel: null,
      capabilities: null,
      jobProgress: null,
      machineStatus: null,
      connectionPreview: false,
    });
    useProjectStore.setState({ project: null, selectedLayerId: null });
    useUiStore.setState({ jobOptions: { ...DEFAULT_JOB_OPTIONS } });
    useAppStore.setState({ settings: makeAppSettings() });
  });
});

function renderWithI18n(ui: React.ReactElement) {
  return render(<I18nextProvider i18n={i18n}>{ui}</I18nextProvider>);
}

describe('Z-axis ergonomics (SubLayerStack & ZAxisFields)', () => {
  it('shows z_step_per_pass_mm only when supports_z_moves && passes > 1', () => {
    const profile = makeMachineProfile({ id: 'grbl-z', supports_z_moves: true });
    const updateCutEntry = vi.fn().mockResolvedValue(true);

    // 1 pass -> hidden
    const singlePassLayer = makeLayer({
      id: 'layer-1',
      vector_settings: { ...defaultVectorSettings(), passes: 1 },
    });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({
      project: makeProject({ layers: [singlePassLayer] }),
      selectedLayerId: 'layer-1',
      updateCutEntry,
    });
    const { rerender } = renderWithI18n(<SubLayerStack layerId="layer-1" />);
    expect(screen.queryByTestId('sub-layer-z-step-entry-1')).not.toBeInTheDocument();

    // 3 passes -> shown with hint
    const multiPassLayer = makeLayer({
      id: 'layer-1',
      z_step_per_pass_mm: -1.0,
      vector_settings: { ...defaultVectorSettings(), passes: 3 },
    });
    act(() => {
      useProjectStore.setState({
        project: makeProject({ layers: [multiPassLayer] }),
        selectedLayerId: 'layer-1',
        updateCutEntry,
      });
    });
    rerender(
      <I18nextProvider i18n={i18n}>
        <SubLayerStack layerId="layer-1" />
      </I18nextProvider>,
    );
    expect(screen.getByTestId('sub-layer-z-step-entry-1')).toBeInTheDocument();
    expect(screen.getByTestId('sub-layer-z-step-hint-entry-1')).toHaveTextContent('-2 mm');
  });

  it('ZAxisFields hides z_mode, reverse, and optimize until supports_z_moves is enabled', () => {
    const handlers = {
      onChangeSupportsZ: vi.fn(),
      onChangeFeed: vi.fn(),
      onChangeMode: vi.fn(),
      onChangeReverse: vi.fn(),
      onChangeOptimize: vi.fn(),
    };
    const { rerender } = renderWithI18n(
      <ZAxisFields
        profile={{
          supports_z_moves: false,
          z_move_feed_mm_min: 300,
          z_mode: 'relative_temporary',
          z_reverse_direction: false,
          optimize_z_moves: false,
        }}
        displayUnit="mm"
        speedTimeUnit="minutes"
        {...handlers}
      />,
    );
    expect(screen.queryByTestId('z-mode-select')).not.toBeInTheDocument();

    rerender(
      <I18nextProvider i18n={i18n}>
        <ZAxisFields
          profile={{
            supports_z_moves: true,
            z_move_feed_mm_min: 300,
            z_mode: 'relative_temporary',
            z_reverse_direction: false,
            optimize_z_moves: false,
          }}
          displayUnit="mm"
          speedTimeUnit="minutes"
          {...handlers}
        />
      </I18nextProvider>,
    );
    expect(screen.getByTestId('z-mode-select')).toBeInTheDocument();
    expect(screen.getByTestId('z-reverse-toggle')).toBeInTheDocument();
    expect(screen.getByTestId('z-optimize-toggle')).toBeInTheDocument();
  });
});

describe('Per-sub-layer Constant Power (M3/M4)', () => {
  it('shows power mode selector only when profile does not force constant power', () => {
    const grbl = makeMachineProfile({ id: 'grbl-dyn', use_constant_power: false });
    const layer = makeLayer({ id: 'layer-1' });
    const updateCutEntry = vi.fn().mockResolvedValue(true);
    useMachineStore.setState({ profiles: [grbl], activeProfileId: grbl.id });
    useProjectStore.setState({
      project: makeProject({ layers: [layer] }),
      selectedLayerId: 'layer-1',
      updateCutEntry,
    });
    const { rerender } = renderWithI18n(<SubLayerStack layerId="layer-1" />);
    expect(screen.getByTestId('sub-layer-power-mode-entry-1')).toBeInTheDocument();

    // When profile forces constant power, selector is hidden.
    const forced = makeMachineProfile({ id: 'grbl-m3', use_constant_power: true });
    act(() => {
      useMachineStore.setState({ profiles: [forced], activeProfileId: forced.id });
    });
    rerender(
      <I18nextProvider i18n={i18n}>
        <SubLayerStack layerId="layer-1" />
      </I18nextProvider>,
    );
    expect(screen.queryByTestId('sub-layer-power-mode-entry-1')).not.toBeInTheDocument();
  });
});

describe('K40 (Lihuiyu) panel-power UX & pause between layers', () => {
  it('locks software power slider and renders Set power on machine panel badge', () => {
    const k40 = makeMachineProfile({
      id: 'k40-m2',
      firmware_type: 'lihuiyu',
    });
    const layer = makeLayer({ id: 'layer-1' });
    useMachineStore.setState({
      profiles: [k40],
      activeProfileId: k40.id,
      runtimeControllerModel: 'lihuiyu_m2_nano',
    });
    useProjectStore.setState({
      project: makeProject({ layers: [layer] }),
      selectedLayerId: 'layer-1',
    });

    renderWithI18n(<SubLayerStack layerId="layer-1" />);
    expect(screen.getByTestId('hardware-panel-power-badge')).toHaveTextContent(
      'Set power on machine panel',
    );
    expect(screen.getByTestId('sub-layer-power-slider-entry-1')).toBeDisabled();
    expect(screen.queryByTestId('sub-layer-power-mode-entry-1')).not.toBeInTheDocument();
  });

  it('shows Pause between layers toggle in LaserPanel for Lihuiyu profiles', () => {
    const k40 = makeMachineProfile({
      id: 'k40-m2',
      firmware_type: 'lihuiyu',
    });
    useMachineStore.setState({
      profiles: [k40],
      activeProfileId: k40.id,
      runtimeControllerModel: 'lihuiyu_m2_nano',
      sessionState: 'ready',
    });
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer()] }) });

    renderWithI18n(<LaserPanel />);
    const toggle = screen.getByTestId('lihuiyu-pause-between-layers-toggle');
    expect(toggle).toBeInTheDocument();
    fireEvent.click(toggle);
    expect(useUiStore.getState().jobOptions.pause_between_layers).toBe(true);
  });
});

describe('Rotary ergonomics (Quick control, Test Turn, 4th-axis A)', () => {
  it('renders warning pill when active and toggles rotary on click', () => {
    const onToggle = vi.fn();
    const profile = makeMachineProfile({
      id: 'grbl-rot',
      rotary_enabled: true,
      rotary_type: 'chuck',
      rotary_axis: 'a',
      rotary_object_diameter_mm: 75,
    });
    renderWithI18n(
      <RotaryQuickControl profile={profile} displayUnit="mm" onToggle={onToggle} />,
    );
    expect(screen.getByTestId('rotary-active-pill')).toHaveTextContent('Rotary Mode Active');
    expect(screen.getByTestId('rotary-active-pill')).toHaveTextContent('Axis A');
    fireEvent.click(screen.getByTestId('rotary-quick-toggle'));
    expect(onToggle).toHaveBeenCalledWith(false);
  });

  it('gates 4th-axis A capability to grblHAL, FluidNC, Marlin, and Smoothieware', () => {
    expect(
      machineCapabilities(makeMachineProfile({ firmware_type: 'grbl' }) as MachineProfile)
        .rotaryAxisA,
    ).toBe(false);
    for (const fw of ['grblhal', 'fluidnc', 'marlin', 'smoothieware']) {
      expect(
        machineCapabilities(makeMachineProfile({ firmware_type: fw }) as MachineProfile)
          .rotaryAxisA,
      ).toBe(true);
    }
  });

  it('triggers G-code Rotary Test Turn (+360/-360) from DeviceSettingsDialog', async () => {
    const turnSpy = vi
      .spyOn(machineService, 'gcodeRotaryTestTurn')
      .mockResolvedValue(undefined);
    const profile = makeMachineProfile({
      id: 'grblhal-1',
      firmware_type: 'grblhal',
      rotary_enabled: true,
      rotary_axis: 'a',
      rotary_mm_per_rotation: 360,
    });
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      sessionState: 'ready',
      runtimeControllerModel: 'grbl_hal',
      capabilities: {
        can_run_job: true,
        can_home: true,
        can_jog: true,
        can_jog_continuous: true,
        can_unlock: true,
        can_pause_resume: true,
        can_set_origin: true,
        can_frame: true,
        can_manual_fire: true,
        can_adjust_overrides: true,
        reports_absolute_position: true,
        supports_rotary: true,
        supports_cylinder: false,
        supports_camera_alignment: true,
      },
    });

    renderWithI18n(<DeviceSettingsDialog initialTab="machine" onClose={() => {}} />);
    await act(async () => {
      fireEvent.click(screen.getByTestId('rotary-test-turn-forward'));
    });
    expect(turnSpy).toHaveBeenCalledWith(1, {
      axis: 'a',
      mmPerRotation: 360,
      reverseDirection: false,
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId('rotary-test-turn-reverse'));
    });
    expect(turnSpy).toHaveBeenCalledWith(-1, {
      axis: 'a',
      mmPerRotation: 360,
      reverseDirection: false,
    });
  });
});
