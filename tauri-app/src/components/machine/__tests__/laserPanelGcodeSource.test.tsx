import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { LaserPanel } from '../LaserPanel';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import {
  makeLayer,
  makeMachineProfile,
  makeMachineStatus,
  makeProject,
  makeProjectObject,
} from '../../../test-utils/projectFixtures';
import type { DeviceCapabilities, GcodeLaserSource } from '../../../types/machine';

vi.mock('../../../hooks/useMachinePolling', () => ({ useMachinePolling: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialMachine = useMachineStore.getState();
const initialUi = useUiStore.getState();

const DUAL_SOURCES: GcodeLaserSource[] = [
  {
    id: 'diode_450nm',
    name: '450 nm Blue Diode',
    wavelength_nm: 450,
    kind: 'diode',
    select_gcode: 'M500 D12',
    visible_for_framing: true,
  },
  {
    id: 'ir_1030nm',
    name: '1030 nm Infrared',
    wavelength_nm: 1030,
    kind: 'infrared',
    select_gcode: 'M500 D11',
    visible_for_framing: false,
  },
];

const READY_CAPABILITIES: DeviceCapabilities = {
  can_home: true,
  can_jog: true,
  can_jog_continuous: true,
  can_unlock: true,
  can_pause_resume: true,
  can_set_origin: true,
  can_frame: true,
  can_run_job: true,
  reports_absolute_position: true,
  can_manual_fire: true,
  can_adjust_overrides: true,
  supports_rotary: true,
  supports_cylinder: false,
  supports_camera_alignment: true,
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
  useUiStore.setState(initialUi, true);
});

function setupPanel(opts: {
  gcodeSources?: GcodeLaserSource[];
  layerSourceId?: string | null;
}) {
  const frameJob = vi.fn().mockResolvedValue(null);
  const profile = makeMachineProfile({
    id: 'p1',
    name: 'Falcon T1C',
    ...(opts.gcodeSources ? { gcode_sources: opts.gcodeSources } : {}),
  });
  const layer = makeLayer({ id: 'l1', enabled: true });
  layer.entries[0].gcode_source_id = opts.layerSourceId ?? null;
  const project = makeProject({
    layers: [layer],
    objects: [makeProjectObject({layer_id:layer.id})],
    assets: [],
  });
  useProjectStore.setState({ project, selectedLayerId: 'l1' });
  useMachineStore.setState({
    profiles: [profile],
    activeProfileId: 'p1',
    sessionState: 'ready',
    machineStatus: makeMachineStatus({ run_state: 'idle' }),
    capabilities: READY_CAPABILITIES,
    frameJob,
  });
  render(<LaserPanel />);
  return { frameJob };
}

describe('LaserPanel dual-source G-code summary and visible-source framing', () => {
  it('hides multi-source summary and visible-framing notice on single-source profiles', () => {
    setupPanel({ layerSourceId: null });
    expect(screen.queryByTestId('gcode-source-summary')).toBeNull();
    expect(screen.queryByTestId('visible-source-frame-section')).toBeNull();
  });

  it('shows planned IR source summary and visible-source framing indicator by default', async () => {
    const { frameJob } = setupPanel({
      gcodeSources: DUAL_SOURCES,
      layerSourceId: 'ir_1030nm',
    });

    const summary = screen.getByTestId('gcode-source-summary');
    expect(summary.textContent).toContain('1030 nm Infrared');

    const notice = screen.getByTestId('visible-source-frame-notice');
    expect(notice.textContent).toContain('450 nm Blue Diode');
    expect(notice.textContent).toContain('infrared');

    // Two-step frame confirmation forwards useVisibleSource=true by default.
    fireEvent.click(screen.getByTestId('frame-button'));
    await act(async () => {
      fireEvent.click(screen.getByTestId('frame-button'));
    });
    expect(frameJob).toHaveBeenCalledWith('rectangular', undefined, false, true);
  });

  it('allows toggling visible-source framing off and forwards false to frameJob', async () => {
    const { frameJob } = setupPanel({
      gcodeSources: DUAL_SOURCES,
      layerSourceId: 'ir_1030nm',
    });

    fireEvent.click(screen.getByTestId('visible-source-frame-toggle'));
    expect(screen.queryByTestId('visible-source-frame-notice')).toBeNull();

    fireEvent.click(screen.getByTestId('frame-button'));
    await act(async () => {
      fireEvent.click(screen.getByTestId('frame-button'));
    });
    expect(frameJob).toHaveBeenCalledWith('rectangular', undefined, false, false);
  });

  it('alerts when an enabled layer references an unknown G-code source ID', () => {
    setupPanel({
      gcodeSources: DUAL_SOURCES,
      layerSourceId: 'invalid_source',
    });
    const alert = screen.getByTestId('gcode-source-summary-unknown');
    expect(alert.textContent).toContain('invalid_source');
  });
});
