import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { GalvoRotaryQuickControl } from '../GalvoRotaryQuickControl';
import { machineService } from '../../../services/machineService';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';
import type { GalvoProfileSettings, MachineProfile } from '../../../types/machine';

const galvo: GalvoProfileSettings = {
  field_width_mm: 110,
  field_height_mm: 110,
  swap_xy: false,
  flip_x: false,
  flip_y: false,
  sources: [],
};

function makeJczProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return makeMachineProfile({
    id: 'jcz-rotary',
    firmware_type: 'jcz',
    galvo,
    rotary_enabled: false,
    rotary_type: 'chuck',
    rotary_object_diameter_mm: 80,
    galvo_rotary_steps_per_rotation: 3200,
    galvo_rotary_strip_width_mm: 5,
    galvo_rotary_overlap_mm: 0.1,
    ...overrides,
  });
}

describe('GalvoRotaryQuickControl', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('shows compact enable toggle when rotary is off and enables on click', () => {
    const onSave = vi.fn();
    render(
      <GalvoRotaryQuickControl
        profile={makeJczProfile({ rotary_enabled: false })}
        displayUnit="mm"
        connected
        ready
        framing={false}
        onSaveProfile={onSave}
        onStopFrame={vi.fn(async () => {})}
      />,
    );
    expect(screen.queryByTestId('galvo-rotary-active-banner')).toBeNull();
    fireEvent.click(screen.getByTestId('galvo-rotary-quick-toggle'));
    expect(onSave).toHaveBeenCalledWith(expect.objectContaining({ rotary_enabled: true }));
  });

  it('shows amber banner, quick numeric edits, test turn, and centerline framing when enabled', async () => {
    const onSave = vi.fn();
    const onFrameStarted = vi.fn();
    const turnSpy = vi.spyOn(machineService, 'galvoRotaryTurn').mockResolvedValue(true);
    const frameSpy = vi.spyOn(machineService, 'frameGalvoRotaryCenterline').mockResolvedValue(null);

    render(
      <GalvoRotaryQuickControl
        profile={makeJczProfile({ rotary_enabled: true })}
        displayUnit="mm"
        connected
        ready
        framing={false}
        onSaveProfile={onSave}
        onFrameStarted={onFrameStarted}
        onStopFrame={vi.fn(async () => {})}
      />,
    );

    expect(screen.getByTestId('galvo-rotary-active-banner')).not.toBeNull();

    // Edit overlap and commit on blur.
    const overlapInput = screen.getByTestId('galvo-rotary-overlap-input');
    fireEvent.change(overlapInput, { target: { value: '0.15' } });
    fireEvent.blur(overlapInput);
    expect(onSave).toHaveBeenCalledWith(expect.objectContaining({ galvo_rotary_overlap_mm: 0.15 }));

    // Trigger 1-turn test.
    fireEvent.click(screen.getByTestId('galvo-rotary-test-turn'));
    await waitFor(() => expect(turnSpy).toHaveBeenCalledWith(3200, 3200));

    // Trigger centerline framing.
    fireEvent.click(screen.getByTestId('galvo-rotary-frame-centerline'));
    await waitFor(() => expect(frameSpy).toHaveBeenCalledTimes(1));
    expect(onFrameStarted).toHaveBeenCalledWith(null);
  });

  it('stops active framing when Frame Centerline button is clicked while framing', async () => {
    const onStopFrame = vi.fn(async () => {});
    render(
      <GalvoRotaryQuickControl
        profile={makeJczProfile({ rotary_enabled: true })}
        displayUnit="mm"
        connected
        ready={false}
        framing
        onSaveProfile={vi.fn()}
        onStopFrame={onStopFrame}
      />,
    );
    fireEvent.click(screen.getByTestId('galvo-rotary-frame-centerline'));
    await waitFor(() => expect(onStopFrame).toHaveBeenCalledTimes(1));
  });
});
