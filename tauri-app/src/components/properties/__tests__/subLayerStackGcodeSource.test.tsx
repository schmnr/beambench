import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useUiStore } from '../../../stores/uiStore';
import { chooseOptionByValue } from '../../../test-utils/selectHelpers';
import { makeLayer, makeMachineProfile, makeProject } from '../../../test-utils/projectFixtures';
import type { GcodeLaserSource } from '../../../types/machine';
import type { CutEntry, Layer } from '../../../types/project';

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

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
  useUiStore.setState(initialUi, true);
});

function setActiveProfile(gcodeSources?: GcodeLaserSource[]) {
  const profile = makeMachineProfile({
    id: 'p1',
    ...(gcodeSources ? { gcode_sources: gcodeSources } : {}),
  });
  useMachineStore.setState({ profiles: [profile], activeProfileId: 'p1' });
}

function entry(id: string, overrides: Partial<CutEntry> = {}): CutEntry {
  return { ...makeLayer().entries[0], id, ...overrides };
}

function renderLayer(layer: Partial<Layer> & { entries: CutEntry[] }) {
  const updateCutEntry = vi.fn().mockResolvedValue(true);
  useProjectStore.setState({
    project: makeProject({ layers: [makeLayer({ id: 'l1', ...layer })], objects: [], assets: [] }),
    selectedLayerId: 'l1',
    updateCutEntry,
  });
  render(<SubLayerStack layerId="l1" />);
  return updateCutEntry;
}

describe('G-code laser source selector in SubLayerStack', () => {
  it('stays hidden on single-source G-code profiles', () => {
    setActiveProfile();
    renderLayer({ entries: [entry('e1')] });
    expect(screen.queryByTestId('gcode-source-control')).toBeNull();

    cleanup();
    setActiveProfile([DUAL_SOURCES[0]]);
    renderLayer({ entries: [entry('e1')] });
    expect(screen.queryByTestId('gcode-source-control')).toBeNull();
  });

  it('shows the selector when gcode_sources has more than one source and updates the entry', async () => {
    setActiveProfile(DUAL_SOURCES);
    const updateCutEntry = renderLayer({ entries: [entry('e1')] });

    expect(screen.getByTestId('gcode-source-control')).toBeTruthy();
    expect(screen.queryByTestId('gcode-source-ir-hint')).toBeNull();

    await chooseOptionByValue('Laser source', 'ir_1030nm');
    expect(updateCutEntry).toHaveBeenCalledWith('l1', 'e1', { gcode_source_id: 'ir_1030nm' });
  });

  it('displays an infrared safety hint when an invisible source is selected', () => {
    setActiveProfile(DUAL_SOURCES);
    renderLayer({ entries: [entry('e1', { gcode_source_id: 'ir_1030nm' })] });
    expect(screen.getByTestId('gcode-source-ir-hint')).toBeTruthy();
  });

  it('warns fail-closed when an entry references an unknown source ID', () => {
    setActiveProfile(DUAL_SOURCES);
    renderLayer({ entries: [entry('e1', { gcode_source_id: 'removed_source' })] });
    const warning = screen.getByTestId('gcode-source-unknown-warning');
    expect(warning.textContent).toContain('removed_source');
  });

  it('keeps the active tab and keyboard focus together across a long stack', () => {
    setActiveProfile(DUAL_SOURCES);
    renderLayer({entries: Array.from({length: 8}, (_, i) =>
      entry('entry-' + i, {gcode_source_id: 'diode_450nm'}))});
    const tabs = screen.getAllByRole('tab');
    tabs[0].focus();
    for (const [key, index] of [['ArrowLeft', 7], ['Home', 0], ['End', 7], ['ArrowRight', 0]] as const) {
      fireEvent.keyDown(document.activeElement!, {key});
      expect(document.activeElement).toBe(tabs[index]);
      expect(tabs[index].getAttribute('aria-selected')).toBe('true');
      expect(tabs.filter(tab => tab.tabIndex === 0)).toEqual([tabs[index]]);
    }
  });

  it('labels multi-sub-layer tabs with each sub-layer source name', () => {
    setActiveProfile(DUAL_SOURCES);
    renderLayer({
      entries: [
        entry('e1', { gcode_source_id: 'diode_450nm' }),
        entry('e2', { gcode_source_id: 'ir_1030nm' }),
      ],
    });
    expect(screen.getByTestId('sub-layer-tab-0').textContent).toContain('450 nm Blue Diode');
    expect(screen.getByTestId('sub-layer-tab-1').textContent).toContain('1030 nm Infrared');
  });
});
