import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';
import {
  CustomGcodeDialectEditor,
  buildLocalCustomGcodePreview,
  presetCustomGcodeDialect,
  shouldShowCustomGcodeDialect,
} from '../CustomGcodeDialectEditor';
import type { MachineProfile } from '../../../types/machine';
import { machineCapabilities } from '../../../utils/machineCapabilities';
import { createNewProfileDraft, type ProfileFieldUpdater } from '../../../utils/profileDraft';
import { chooseOptionByValue } from '../../../test-utils/selectHelpers';

const mockInvoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    ...createNewProfileDraft('Custom Dialect Test'),
    ...overrides,
  };
}

function Harness({
  initial,
  onChange,
}: {
  initial: MachineProfile;
  onChange?: (next: MachineProfile) => void;
}) {
  const [profile, setProfile] = useState<MachineProfile>(initial);
  const features = machineCapabilities(profile);
  const updateField: ProfileFieldUpdater = (field, value) => {
    setProfile((prev) => {
      const next = { ...prev, [field]: value };
      onChange?.(next);
      return next;
    });
  };
  return (
    <CustomGcodeDialectEditor
      profile={profile}
      features={features}
      updateField={updateField}
    />
  );
}

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue({
    valid: true,
    lines: [
      'G90',
      'G21',
      'M5',
      'M8',
      'G0 X10.000 Y10.000',
      'M4 S500',
      'G1 X20.000 Y10.000 S500 F1200',
      'G1 X20.000 Y20.000 S500 F1200',
      'M5',
      'M9',
    ],
    errors: [],
  });
});

afterEach(() => {
  cleanup();
});

describe('CustomGcodeDialectEditor', () => {
  it('shows strictly for G-code profiles and hides on galvo, Ruida, Lihuiyu, xTool V2/D1, and Aliencell', () => {
    const allowedFirmwares = ['grbl', 'GRBL', 'marlin', 'smoothieware', 'grblhal', 'fluidnc'];
    for (const firmware_type of allowedFirmwares) {
      const profile = makeProfile({ firmware_type });
      expect(
        shouldShowCustomGcodeDialect(profile, machineCapabilities(profile)),
        `expected visible for ${firmware_type}`,
      ).toBe(true);
    }

    const blockedProfiles: MachineProfile[] = [
      makeProfile({
        firmware_type: 'bsl',
        galvo: {
          field_width_mm: 110,
          field_height_mm: 110,
          swap_xy: false,
          flip_x: false,
          flip_y: false,
          sources: [{ id: 'fiber', kind: 'fiber' }],
        },
      }),
      makeProfile({
        firmware_type: 'jcz',
        galvo: {
          field_width_mm: 110,
          field_height_mm: 110,
          swap_xy: false,
          flip_x: false,
          flip_y: false,
          sources: [{ id: 'fiber', kind: 'fiber' }],
        },
      }),
      makeProfile({ firmware_type: 'ruida' }),
      makeProfile({ firmware_type: 'lihuiyu' }),
      makeProfile({ firmware_type: 'xtool_v2' }),
      makeProfile({ firmware_type: 'xtool_d1' }),
      makeProfile({ firmware_type: 'xtool_m1' }),
      makeProfile({ firmware_type: 'aliencell_wifi' }),
    ];

    for (const profile of blockedProfiles) {
      expect(
        shouldShowCustomGcodeDialect(profile, machineCapabilities(profile)),
        `expected hidden for ${profile.firmware_type}`,
      ).toBe(false);
      const { container } = render(<Harness initial={profile} />);
      expect(container.firstChild).toBeNull();
      cleanup();
    }
  });

  it.each([';M5', '(M5)', '123 ;M107', '(test; M5) ;M5', '(a)\n;M5'])(
    'rejects a laser_off template without a command outside comments (%s)', (laser_off) => {
      const preset = presetCustomGcodeDialect('grbl');
      expect(buildLocalCustomGcodePreview({ ...preset, laser_off }).valid).toBe(false);
      expect(buildLocalCustomGcodePreview({ ...preset, laser_off: laser_off + '\n(note;)M5' }).valid).toBe(true);
    },
  );

  it('drops a stale controller preview as soon as its template changes', async () => {
    mockInvoke.mockResolvedValueOnce({ valid: true, errors: [], lines: ['OLD PREVIEW'] });
    render(<Harness initial={makeProfile()} />);
    fireEvent.click(screen.getByTestId('custom-gcode-dialect-toggle'));
    fireEvent.click(screen.getByTestId('custom-gcode-enabled-toggle'));
    await screen.findByText('OLD PREVIEW');
    mockInvoke.mockImplementationOnce(() => new Promise(() => {}));
    fireEvent.change(screen.getByTestId('custom-gcode-laser-off-input'), { target: { value: 'M107' } });
    expect(screen.getByTestId('custom-gcode-preview')).not.toHaveTextContent('OLD PREVIEW');
  });

  it('defaults to Export-Only, loads base-flavor presets, validates mandatory laser_off, and renders live preview', async () => {
    let latest = makeProfile({ firmware_type: 'GRBL', s_value_max: 1000 });
    render(
      <Harness
        initial={latest}
        onChange={(next) => {
          latest = next;
        }}
      />,
    );

    fireEvent.click(screen.getByTestId('custom-gcode-dialect-toggle'));
    fireEvent.click(screen.getByTestId('custom-gcode-enabled-toggle'));

    // Defaults to Export-Only with live streaming unchecked.
    expect(latest.custom_gcode_dialect?.enabled).toBe(true);
    expect(latest.custom_gcode_dialect?.allow_live_streaming).toBe(false);
    expect(screen.getByTestId('custom-gcode-mode-badge')).toHaveTextContent('Export-Only');
    expect(screen.getByTestId('custom-gcode-allow-live-toggle')).not.toBeChecked();

    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith(
        'preview_custom_gcode_dialect',
        expect.objectContaining({
          sValueMax: 1000,
        }),
      ),
    );
    expect(screen.getByTestId('custom-gcode-preview')).toHaveTextContent('G0 X10.000 Y10.000');

    // Load Marlin preset.
    await chooseOptionByValue('Base flavor', 'marlin');
    fireEvent.click(screen.getByTestId('custom-gcode-load-preset-btn'));
    expect(latest.custom_gcode_dialect?.base_flavor).toBe('marlin');
    expect(latest.custom_gcode_dialect?.dwell).toBe('G4 P{p_ms}');
    expect(latest.custom_gcode_dialect?.laser_on).toBe('M3 S{s}');

    // Clearing laser_off surfaces inline mandatory error banner.
    mockInvoke.mockResolvedValue({
      valid: false,
      lines: [],
      errors: ['laser_off template is mandatory and cannot be empty'],
    });
    fireEvent.change(screen.getByTestId('custom-gcode-laser-off-input'), {
      target: { value: '' },
    });
    expect(screen.getByTestId('custom-gcode-laser-off-error')).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByTestId('custom-gcode-validation-errors')).toHaveTextContent('laser_off'),
    );

    // Restoring laser_off clears the inline error and updates preview.
    mockInvoke.mockResolvedValue({
      valid: true,
      lines: ['G90', 'G21', 'M107', 'G0 X10.000 Y10.000', 'M3 S500', 'G1 X20.000 Y10.000 S500 F1200', 'M107'],
      errors: [],
    });
    fireEvent.change(screen.getByTestId('custom-gcode-laser-off-input'), {
      target: { value: 'M107' },
    });
    expect(screen.queryByTestId('custom-gcode-laser-off-error')).toBeNull();
    await waitFor(() =>
      expect(screen.getByTestId('custom-gcode-preview')).toHaveTextContent('M107'),
    );

    // A GRBL session cannot opt into Marlin dwell units.
    expect(screen.getByTestId('custom-gcode-allow-live-toggle')).toBeDisabled();
    await chooseOptionByValue('Base flavor', 'grbl');
    fireEvent.click(screen.getByTestId('custom-gcode-load-preset-btn'));
    await act(async () => { fireEvent.click(screen.getByTestId('custom-gcode-allow-live-toggle')); });
    expect(latest.custom_gcode_dialect?.allow_live_streaming).toBe(true);
    expect(screen.getByTestId('custom-gcode-mode-badge')).toHaveTextContent('Live (Sync)');
    await act(async () => { await chooseOptionByValue('Base flavor', 'smoothieware'); });
    expect(latest.custom_gcode_dialect?.allow_live_streaming).toBe(false);
    expect(screen.getByTestId('custom-gcode-allow-live-toggle')).toBeDisabled();
  });
});
