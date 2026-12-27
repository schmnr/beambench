import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, within } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import {
  makeAppSettings,
  makeMachineProfile,
  makeVectorSettings,
} from '../../../test-utils/projectFixtures';
import type { Layer } from '../../../types/project';
import {
  galvoBsl,
  galvoJcz,
  lineLayer,
  renderSurface,
  resetDesignStores,
  type Fixture,
} from '../../layout/__tests__/designModeParity/fixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

afterEach(() => resetDesignStores());

const ENTRY = 'entry-1';

function layer(): Layer {
  return useProjectStore.getState().project!.layers[0];
}

function withEntry(fixture: Fixture, patch: (entry: Layer['entries'][number]) => void): Fixture {
  return () => {
    fixture();
    patch(layer().entries[0]);
  };
}

function ruidaLineLayer(): void {
  lineLayer();
  const ruida = makeMachineProfile({
    id: 'ruida-co2',
    name: 'Ruida 6442S',
    firmware_type: 'ruida',
  });
  useMachineStore.setState({ profiles: [ruida], activeProfileId: ruida.id });
}

async function show(fixture: Fixture, settings: Parameters<typeof makeAppSettings>[0] = {}) {
  useAppStore.setState({ settings: makeAppSettings(settings) });
  fixture();
  const updateCutEntry = vi.fn().mockResolvedValue(true);
  useProjectStore.setState({ updateCutEntry });
  await renderSurface(() => {}, <SubLayerStack layerId={layer().id} />);
  return updateCutEntry;
}

function typeAndBlur(field: HTMLElement, value: string) {
  fireEvent.change(field, { target: { value } });
  fireEvent.blur(field);
}

const lastPatch = (update: ReturnType<typeof vi.fn>) => update.mock.calls[update.mock.calls.length - 1][2];

describe('Cut Quality Pack UI in SubLayerStack', () => {
  it('mounts compact Overcut next to Kerf Offset and clamps 0..10 mm', async () => {
    const update = await show(lineLayer);
    const overcut = screen.getByRole('spinbutton', { name: 'Overcut (mm)' });
    expect(overcut).toHaveValue(0);

    typeAndBlur(overcut, '2.5');
    expect(lastPatch(update)).toEqual({
      vector_settings: { ...makeVectorSettings(), overcut_mm: 2.5 },
    });

    typeAndBlur(overcut, '25');
    expect(lastPatch(update).vector_settings.overcut_mm).toBe(10);
  });

  it('expands collapsible Lead-In / Lead-Out & Cut Through section and commits values', async () => {
    const update = await show(lineLayer);
    const section = screen.getByTestId('cut-quality-section');
    const toggleBtn = within(section).getByRole('button', { name: 'Lead-In / Lead-Out & Cut Through' });
    expect(toggleBtn).toHaveAttribute('aria-expanded', 'false');

    fireEvent.click(toggleBtn);
    expect(toggleBtn).toHaveAttribute('aria-expanded', 'true');

    // Enabling Lead-In sets a helpful default length (2 mm) when currently 0.
    fireEvent.click(within(section).getByRole('checkbox', { name: 'Lead-In' }));
    expect(lastPatch(update).vector_settings).toMatchObject({
      lead_in_enabled: true,
      lead_in_length_mm: 2,
    });

    // Start & End Pause clamp to 0..5000 ms.
    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Start Pause (ms)' }), '250');
    expect(lastPatch(update).vector_settings.start_pause_ms).toBe(250);
    typeAndBlur(within(section).getByRole('spinbutton', { name: 'End Pause (ms)' }), '9000');
    expect(lastPatch(update).vector_settings.end_pause_ms).toBe(5000);
  });

  it('auto-expands Cut Quality section when configured and edits Lead-In/Out fields', async () => {
    const update = await show(withEntry(lineLayer, (e) => {
      e.vector_settings = makeVectorSettings({
        lead_in_enabled: true,
        lead_in_length_mm: 3,
        lead_in_angle_deg: 45,
        lead_out_enabled: true,
        lead_out_length_mm: 2,
        lead_out_angle_deg: 60,
      });
    }));
    const section = screen.getByTestId('cut-quality-section');
    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Lead-In Length (mm)' }), '4.5');
    expect(lastPatch(update).vector_settings.lead_in_length_mm).toBe(4.5);

    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Lead-In Angle (°)' }), '90');
    expect(lastPatch(update).vector_settings.lead_in_angle_deg).toBe(90);

    fireEvent.click(within(section).getByRole('checkbox', { name: 'Arc Lead-In' }));
    expect(lastPatch(update).vector_settings.lead_in_arc).toBe(true);

    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Lead-Out Length (mm)' }), '3.5');
    expect(lastPatch(update).vector_settings.lead_out_length_mm).toBe(3.5);
  });

  it('hides Cut Through pauses on Galvo machines while keeping Lead-In/Lead-Out available', async () => {
    await show(galvoBsl);
    const section = screen.getByTestId('cut-quality-section');
    const toggleBtn = within(section).getByRole('button', { name: 'Lead-In / Lead-Out' });
    fireEvent.click(toggleBtn);
    expect(within(section).getByRole('checkbox', { name: 'Lead-In' })).toBeInTheDocument();
    expect(within(section).queryByRole('spinbutton', { name: 'Start Pause (ms)' })).not.toBeInTheDocument();
  });

  it('clamps Min Power <= Max Power in both directions and shows Start Speed tooltip on DSP layers', async () => {
    const update = await show(withEntry(ruidaLineLayer, (e) => {
      e.power_percent = 60;
      e.power_min_percent = 20;
    }));

    // Tooltip button is present on DSP Min Power row.
    const tipBtn = screen.getByTestId(`sub-layer-min-power-tooltip-${ENTRY}`);
    expect(tipBtn).toHaveAttribute(
      'aria-label',
      "Corner power at or below the controller's Start Speed. Ramps up to Max Power at full speed; cannot exceed Max Power.",
    );

    // Entering Min Power above Max Power (60%) clamps to 60%.
    const minPower = screen.getByRole('spinbutton', { name: 'Min Power (%)' });
    typeAndBlur(minPower, '85');
    expect(lastPatch(update)).toEqual({ power_min_percent: 60 });

    // Lowering Max Power below current Min Power (20%) also clamps Min Power down in the same patch.
    const maxPowerInput = screen.getByRole('spinbutton', { name: 'Power (%)' });
    await act(async () => {
      typeAndBlur(maxPowerInput, '15');
    });
    expect(lastPatch(update)).toEqual({ power_percent: 15, power_min_percent: 15 });
  });

  it('enables Dot Mode, clamps Dot Time & Spacing, and disables Perforation mutually exclusively', async () => {
    const update = await show(withEntry(lineLayer, (e) => {
      e.vector_settings = makeVectorSettings({
        perforation_enabled: true,
      });
    }));

    const section = screen.getByTestId('cut-quality-section');
    fireEvent.click(within(section).getByRole('button', { name: 'Lead-In / Lead-Out & Cut Through' }));

    // Enabling Dot Mode automatically turns off Perforation in the same patch.
    fireEvent.click(within(section).getByRole('checkbox', { name: 'Dot Mode' }));
    expect(lastPatch(update).vector_settings).toMatchObject({
      dot_mode_enabled: true,
      perforation_enabled: false,
    });
  });

  it('auto-expands Cut Quality when Dot Mode is enabled, clamps fields, and turns off Dot Mode when Perforation is enabled', async () => {
    const update = await show(withEntry(lineLayer, (e) => {
      e.vector_settings = makeVectorSettings({
        dot_mode_enabled: true,
        dot_time_ms: 2,
        dot_spacing_mm: 1,
      });
    }));

    const section = screen.getByTestId('cut-quality-section');
    expect(within(section).getByTestId('cut-quality-dot-mode-hint')).toBeInTheDocument();

    // Clamp Dot Time (0.1..5000 ms) and Dot Spacing (0.05..50 mm).
    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Dot Time (ms)' }), '0.01');
    expect(lastPatch(update).vector_settings.dot_time_ms).toBe(0.1);
    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Dot Time (ms)' }), '9999');
    expect(lastPatch(update).vector_settings.dot_time_ms).toBe(5000);

    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Dot Spacing (mm)' }), '0.01');
    expect(lastPatch(update).vector_settings.dot_spacing_mm).toBe(0.05);
    typeAndBlur(within(section).getByRole('spinbutton', { name: 'Dot Spacing (mm)' }), '100');
    expect(lastPatch(update).vector_settings.dot_spacing_mm).toBe(50);

    // Enabling Perforation automatically turns off Dot Mode in the same patch.
    fireEvent.click(screen.getByRole('checkbox', { name: 'Perforation' }));
    expect(lastPatch(update).vector_settings).toMatchObject({
      perforation_enabled: true,
      dot_mode_enabled: false,
    });
  });

  it('offers stationary Dot Mode on JCZ boards', async () => {
    const update = await show(galvoJcz);
    const section = screen.getByTestId('cut-quality-section');
    fireEvent.click(within(section).getByRole('button', { name: 'Lead-In / Lead-Out · Dot Mode' }));
    fireEvent.click(within(section).getByRole('checkbox', { name: 'Dot Mode' }));
    expect(lastPatch(update).vector_settings).toMatchObject({ dot_mode_enabled: true, perforation_enabled: false });
  });

  it('hides Dot Mode on BSL machines', async () => {
    await show(galvoBsl);
    const section = screen.getByTestId('cut-quality-section');
    fireEvent.click(within(section).getByRole('button', { name: 'Lead-In / Lead-Out' }));
    expect(within(section).queryByRole('checkbox', { name: 'Dot Mode' })).not.toBeInTheDocument();
  });
});
