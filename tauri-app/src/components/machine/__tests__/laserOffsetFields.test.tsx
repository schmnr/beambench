import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { LaserOffsetFields } from '../LaserOffsetFields';

describe('LaserOffsetFields xTool D1 pointer alignment quick presets', () => {
  it('hides xTool D1 quick-preset chips on non-D1 profiles', () => {
    for (const profile of [
      { firmware_type: 'grbl', preset_id: 'xtool_s1_20w', enable_laser_offset: false, laser_offset_x: 0, laser_offset_y: 0 },
      { firmware_type: 'ruida', preset_id: null, enable_laser_offset: false, laser_offset_x: 0, laser_offset_y: 0 },
      { firmware_type: 'grbl', preset_id: 'wecreat_lumos', enable_laser_offset: true, laser_offset_x: -16, laser_offset_y: 0 },
    ]) {
      const { unmount } = render(
        <LaserOffsetFields
          profile={profile}
          displayUnit="mm"
          onChangeEnabled={vi.fn()}
          onChangeX={vi.fn()}
          onChangeY={vi.fn()}
        />,
      );
      expect(screen.queryByTestId('xtool-d1-pointer-presets')).toBeNull();
      unmount();
    }
  });

  it('shows 1-click Pointer Alignment chips on xTool D1 / D1 Pro profiles and populates (-16, 0), (0, -21), and (0, 0)', () => {
    const onApplyPreset = vi.fn();
    const { rerender } = render(
      <LaserOffsetFields
        profile={{
          firmware_type: 'xtool_d1',
          preset_id: 'xtool_d1_pro_20w_usb',
          enable_laser_offset: false,
          laser_offset_x: 0,
          laser_offset_y: 0,
        }}
        displayUnit="mm"
        onChangeEnabled={vi.fn()}
        onChangeX={vi.fn()}
        onChangeY={vi.fn()}
        onApplyPreset={onApplyPreset}
      />,
    );

    expect(screen.getByTestId('xtool-d1-pointer-presets')).toBeTruthy();
    expect(screen.getByTestId('xtool-d1-pointer-preset-laser_spot').getAttribute('aria-pressed')).toBe('true');

    fireEvent.click(screen.getByTestId('xtool-d1-pointer-preset-crosshair_5w_10w_20w'));
    expect(onApplyPreset).toHaveBeenLastCalledWith(true, -16, 0);

    fireEvent.click(screen.getByTestId('xtool-d1-pointer-preset-crosshair_pro_40w'));
    expect(onApplyPreset).toHaveBeenLastCalledWith(true, 0, -21);

    rerender(
      <LaserOffsetFields
        profile={{
          firmware_type: 'xtool_d1',
          preset_id: 'xtool_d1_pro_40w_wifi',
          enable_laser_offset: true,
          laser_offset_x: 0,
          laser_offset_y: -21,
        }}
        displayUnit="mm"
        onChangeEnabled={vi.fn()}
        onChangeX={vi.fn()}
        onChangeY={vi.fn()}
        onApplyPreset={onApplyPreset}
      />,
    );
    expect(screen.getByTestId('xtool-d1-pointer-preset-crosshair_pro_40w').getAttribute('aria-pressed')).toBe('true');

    fireEvent.click(screen.getByTestId('xtool-d1-pointer-preset-laser_spot'));
    expect(onApplyPreset).toHaveBeenLastCalledWith(false, 0, 0);
  });

  it('falls back to individual callbacks when onApplyPreset is omitted', () => {
    const onChangeEnabled = vi.fn();
    const onChangeX = vi.fn();
    const onChangeY = vi.fn();
    render(
      <LaserOffsetFields
        profile={{
          firmware_type: 'xtool_d1_pro',
          enable_laser_offset: false,
          laser_offset_x: 0,
          laser_offset_y: 0,
        }}
        displayUnit="mm"
        onChangeEnabled={onChangeEnabled}
        onChangeX={onChangeX}
        onChangeY={onChangeY}
      />,
    );

    fireEvent.click(screen.getByTestId('xtool-d1-pointer-preset-crosshair_5w_10w_20w'));
    expect(onChangeEnabled).toHaveBeenCalledWith(true);
    expect(onChangeX).toHaveBeenCalledWith(-16);
    expect(onChangeY).toHaveBeenCalledWith(0);
  });
});
