import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { CylinderCorrectionCard } from '../CylinderCorrectionCard';
import { projectService } from '../../../services/projectService';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { wrapBackendError as toUserFacingError } from '../../../i18n/errors';
import { useAppStore } from '../../../stores/appStore';
import { estimatedMirrorDistanceMm } from '../../../types/machine';
import type { MachineProfile } from '../../../types/machine';
import type { CylinderCorrection, CylinderStatus, Project } from '../../../types/project';

vi.mock('../../../services/projectService', () => ({
  projectService: { cylinderStatus: vi.fn() },
}));

const setCylinderCorrection = vi.fn();
const saveProfile = vi.fn();
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const galvo = { field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false, sources: [] };

function show(options: {
  cylinder?: CylinderCorrection | null;
  status?: CylinderStatus | null;
  mirror?: number;
  unit?: 'mm' | 'inches';
  disabled?: boolean;
  galvoLaser?: boolean;
} = {}) {
  useProjectStore.setState({ setCylinderCorrection });
  useMachineStore.setState({ saveProfile });
  vi.mocked(projectService.cylinderStatus).mockResolvedValue(options.status ?? null);
  const project = { objects: [], layers: [], cylinder_correction: options.cylinder } as unknown as Project;
  const profile = {
    id: 'profile-1',
    galvo: options.galvoLaser === false ? null : { ...galvo, mirror_distance_mm: options.mirror },
  } as unknown as MachineProfile;
  return render(
    <CylinderCorrectionCard project={project} profile={profile} displayUnit={options.unit ?? 'mm'}
      disabled={options.disabled} />,
  );
}

const on: CylinderCorrection = { enabled: true, diameter_mm: 75, axis: 'x', concave: false };

it('is off by default, shows only the switch, and asks for nothing', () => {
  show();
  const toggle = screen.getByRole('switch', { name: 'Cylinder correction' });
  expect(toggle.getAttribute('aria-checked')).toBe('false');
  expect(screen.queryByTestId('cylinder-diameter')).toBeNull();
  expect(projectService.cylinderStatus).not.toHaveBeenCalled();
  fireEvent.click(toggle);
  expect(setCylinderCorrection).toHaveBeenCalledWith({ enabled: true, diameter_mm: 75, axis: 'x', concave: false });
});

it('is not shown for a laser that is not a galvo laser', () => {
  const { container } = show({ cylinder: on, galvoLaser: false });
  expect(container.innerHTML).toBe('');
});

it('keeps the diameter, axis and ring checkbox when switched off', () => {
  show({ cylinder: { enabled: true, diameter_mm: 20, axis: 'y', concave: true } });
  fireEvent.click(screen.getByRole('switch', { name: 'Cylinder correction' }));
  expect(setCylinderCorrection).toHaveBeenCalledWith({ enabled: false, diameter_mm: 20, axis: 'y', concave: true });
});

it('saves the diameter in millimetres from either unit and keeps it in range', () => {
  show({ cylinder: on, unit: 'inches' });
  const diameter = screen.getByTestId('cylinder-diameter') as HTMLInputElement;
  expect(diameter.value).toBe('2.9528');
  fireEvent.change(diameter, { target: { value: '2' } });
  fireEvent.blur(diameter);
  expect(setCylinderCorrection).toHaveBeenLastCalledWith({ ...on, diameter_mm: 50.8 });
  cleanup();
  show({ cylinder: on });
  const metric = screen.getByTestId('cylinder-diameter') as HTMLInputElement;
  fireEvent.change(metric, { target: { value: '1' } });
  fireEvent.blur(metric);
  expect(setCylinderCorrection).toHaveBeenLastCalledWith({ ...on, diameter_mm: 3 });
});

it('saves the ring checkbox with the project', () => {
  show({ cylinder: on });
  fireEvent.click(screen.getByTestId('cylinder-concave'));
  expect(setCylinderCorrection).toHaveBeenCalledWith({ ...on, concave: true });
});

it('shows an estimated mirror distance until one is entered, and saves it on the laser', () => {
  expect(estimatedMirrorDistanceMm(galvo)).toBe(264);
  expect(estimatedMirrorDistanceMm({ field_width_mm: 10, field_height_mm: 10 })).toBe(50);
  expect(estimatedMirrorDistanceMm({ field_width_mm: 900, field_height_mm: 1200 })).toBe(2000);
  show({ cylinder: on });
  const mirror = screen.getByTestId('cylinder-mirror-distance') as HTMLInputElement;
  expect(mirror.value).toBe('264');
  expect(screen.getByTestId('cylinder-mirror-hint').textContent).toContain('Estimated from the lens size.');
  fireEvent.change(mirror, { target: { value: '310' } });
  fireEvent.blur(mirror);
  expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({
    id: 'profile-1',
    galvo: expect.objectContaining({ mirror_distance_mm: 310, field_width_mm: 110 }),
  }));
  expect(setCylinderCorrection).not.toHaveBeenCalled();
  cleanup();
  show({ cylinder: on, mirror: 310 });
  expect((screen.getByTestId('cylinder-mirror-distance') as HTMLInputElement).value).toBe('310');
  expect(screen.getByTestId('cylinder-mirror-hint').textContent).not.toContain('Estimated');
});

it('shows the usable width and how far out of focus the furthest edge sits', async () => {
  show({ cylinder: on, status: { centre_line_mm: 55, reach_limit_mm: 50.72, reach_mm: 25, focus_drop_mm: 8.03 } });
  expect((await screen.findByTestId('cylinder-usable-width')).textContent).toBe('Usable width: 101.4 mm');
  expect(screen.getByTestId('cylinder-out-of-focus').textContent).toBe('The furthest edge sits 8.0 mm out of focus.');
  expect(screen.queryByTestId('cylinder-too-wide')).toBeNull();
});

it('says so when the artwork reaches too far, in the chosen unit', async () => {
  show({ cylinder: on, unit: 'inches', status: { centre_line_mm: 55, reach_limit_mm: 50.8, reach_mm: 63.5, focus_drop_mm: 30 } });
  const warning = await screen.findByTestId('cylinder-too-wide');
  expect(warning.textContent).toBe(
    'The artwork reaches 2.500 in from the centre line. This object can take 2.000 in each side.',
  );
  expect(warning.getAttribute('role')).toBe('alert');
  expect(screen.queryByTestId('cylinder-out-of-focus')).toBeNull();
});

it('never names the same number for the reach and the limit', async () => {
  show({ cylinder: on, status: { centre_line_mm: 55, reach_limit_mm: 27.01, reach_mm: 27.04, focus_drop_mm: 10 } });
  expect((await screen.findByTestId('cylinder-too-wide')).textContent).toBe(
    'The artwork reaches 27.1 mm from the centre line. This object can take 27.0 mm each side.',
  );
});

it('holds the mirror distance while a frame is being traced', () => {
  show({ cylinder: on });
  expect((screen.getByTestId('cylinder-mirror-distance') as HTMLInputElement).disabled).toBe(false);
  cleanup();
  useMachineStore.setState({ bslFrame: { id: 'frame-1', projectId: 'project-1' } });
  show({ cylinder: on });
  expect((screen.getByTestId('cylinder-mirror-distance') as HTMLInputElement).disabled).toBe(true);
  expect((screen.getByTestId('cylinder-diameter') as HTMLInputElement).disabled).toBe(false);
  cleanup();
  useMachineStore.setState({ bslFrame: null });
});

it('shows only the usable width when there is nothing to mark', async () => {
  show({ cylinder: on, status: { centre_line_mm: 55, reach_limit_mm: 40, reach_mm: null, focus_drop_mm: null } });
  await screen.findByTestId('cylinder-usable-width');
  expect(screen.queryByTestId('cylinder-out-of-focus')).toBeNull();
  expect(screen.queryByTestId('cylinder-too-wide')).toBeNull();
});

it('asks again when the laser or the work area changes', async () => {
  const status = vi.mocked(projectService.cylinderStatus);
  const project = { objects: [], layers: [], workspace: { bed_width_mm: 110 }, cylinder_correction: on } as unknown as Project;
  const profile = { id: 'profile-1', firmware_type: 'bsl', galvo } as unknown as MachineProfile;
  useProjectStore.setState({ setCylinderCorrection });
  status.mockResolvedValue(null);
  const view = render(<CylinderCorrectionCard project={project} profile={profile} displayUnit="mm" />);
  await waitFor(() => expect(status).toHaveBeenCalledTimes(1));
  view.rerender(<CylinderCorrectionCard project={project} profile={{ ...profile, id: 'profile-2' }} displayUnit="mm" />);
  await waitFor(() => expect(status).toHaveBeenCalledTimes(2));
  view.rerender(<CylinderCorrectionCard project={{ ...project, workspace: { bed_width_mm: 150 } } as unknown as Project}
    profile={{ ...profile, id: 'profile-2' }} displayUnit="mm" />);
  await waitFor(() => expect(status).toHaveBeenCalledTimes(3));
});

it('cannot be changed while a job runs', async () => {
  show({ cylinder: on, disabled: true });
  fireEvent.click(screen.getByRole('switch', { name: 'Cylinder correction' }));
  expect(setCylinderCorrection).not.toHaveBeenCalled();
  expect((screen.getByTestId('cylinder-diameter') as HTMLInputElement).disabled).toBe(true);
  await waitFor(() => expect(projectService.cylinderStatus).toHaveBeenCalled());
});

it('puts the refusal from the laser into plain words and the chosen unit', () => {
  const refusal =
    '[cylinder_out_of_reach] The artwork reaches 63.5 mm from the centre line, but this object can take 50.8 mm each side. Move it closer to the centre, make it narrower, or turn Cylinder correction off.';
  useAppStore.setState({ settings: { display_unit: 'mm' } as never });
  expect(toUserFacingError(refusal)).toContain(
    'The artwork reaches 63.5 mm from the centre line, but this object can take 50.8 mm each side.',
  );
  useAppStore.setState({ settings: { display_unit: 'inches' } as never });
  expect(toUserFacingError(refusal)).toContain('reaches 2.500 in from the centre line');
  expect(toUserFacingError(refusal)).not.toContain('[cylinder_out_of_reach]');
  expect(toUserFacingError('[cylinder_diameter_invalid] x')).toContain('between 3 and 2000 mm');
});
