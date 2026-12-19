import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import '../../../i18n';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import type { Project } from '../../../types/project';
import type { GalvoProfileSettings } from '../../../types/machine';
import { BslCalibration } from '../BslCalibration';
import { BslSourcePass } from '../BslSourcePass';

const galvo: GalvoProfileSettings = {
  field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
  sources: [{ id: 'fiber', name: 'Fiber', kind: 'fiber' }, { id: 'diode', name: 'Blue', kind: 'diode' }],
};
const machine = useMachineStore.getState();
const projectState = useProjectStore.getState();
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useMachineStore.setState(machine);
  useProjectStore.setState(projectState);
});

it('inspects a descending camera table without motion and interpolates the row', async () => {
  const table = vi.spyOn(machineService, 'bslHeightPoints').mockResolvedValue([[20,300,0],[30,100,5]]);
  render(<BslCalibration profileId="a" galvo={galvo} />);
  expect(table).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText('Autofocus height table'));
  const input = await screen.findByLabelText('Y (px)');
  fireEvent.change(input, { target: { value: '200' } });
  fireEvent.blur(input);
  expect(screen.getByText(/25.00.*2.500/)).toBeTruthy();
  expect(table).toHaveBeenCalledWith('a');
});

it('sends only the pointer pair to the saved profile', async () => {
  const reload = vi.fn();
  useMachineStore.setState({ sessionState: 'disconnected', loadProfiles: reload });
  const save = vi.spyOn(machineService, 'setBslPointer').mockResolvedValue({} as never);
  render(<BslCalibration profileId="b" galvo={{ ...galvo, pointer_offset_y_mm: 0.25 }} />);
  fireEvent.click(screen.getByText('Pointer offset'));
  const input = screen.getByLabelText('Pointer offset X (mm)');
  fireEvent.change(input, { target: { value: '-0.35' } });
  fireEvent.blur(input);
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(reload).toHaveBeenCalled());
  expect(save).toHaveBeenCalledExactlyOnceWith('b', [-0.35, 0.25]);
});

it('warns when pointer X and Y exceed the 5 mm total limit', () => {
  useMachineStore.setState({ sessionState: 'disconnected' });
  render(<BslCalibration profileId="b" galvo={galvo} />);
  fireEvent.click(screen.getByText('Pointer offset'));
  const xInput = screen.getByLabelText('Pointer offset X (mm)');
  const yInput = screen.getByLabelText('Pointer offset Y (mm)');
  fireEvent.change(xInput, { target: { value: '4' } });
  fireEvent.blur(xInput);
  fireEvent.change(yInput, { target: { value: '4' } });
  fireEvent.blur(yInput);
  expect(screen.getByRole('alert').textContent).toMatch(/5 mm/);
  expect((screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true);
});

it('picks one source without starting the laser and ignores muted entries', () => {
  const isolate = vi.fn();
  useProjectStore.setState({ setAllLayersEnabled: isolate });
  const project = { metadata: { project_id: 'p' }, layers: [{ enabled: true, entries: [
    { output_enabled: true }, { output_enabled: true, galvo: { source_id: 'diode' } },
    { output_enabled: false, galvo: { source_id: 'unknown' } },
  ] }] } as unknown as Project;
  const props = { project, profileId: 'profile', sources: galvo.sources };
  const { rerender } = render(<BslSourcePass {...props} disabled />);
  fireEvent.click(screen.getByText('Only Blue'));
  expect(isolate).not.toHaveBeenCalled();
  rerender(<BslSourcePass {...props} disabled={false} />);
  fireEvent.click(screen.getByText('Only Fiber'));
  expect(isolate).toHaveBeenCalledExactlyOnceWith({ kind: 'only_galvo_source', profile_id: 'profile', project_id: 'p', source_id: 'fiber' });
});
