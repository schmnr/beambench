import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { BslFramePreview } from '../BslFramePreview';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';

vi.mock('../../../services/machineService', () => ({ machineService: { previewBslFrame: vi.fn() } }));
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
  useMachineStore.setState({
    frameMode: 'rectangular', bslFrame: null, framed: null, frameNotice: null, frameSelectedOnly: false,
    bslFrameError: null,
  });
  useProjectStore.setState({ selectedObjectIds: [] });
});

it('frames the open project and keeps Finish available while the controller is busy', async () => {
  let finish!: () => void;
  vi.mocked(machineService.previewBslFrame).mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
  const stop = vi.fn(async () => { finish(); });
  const ui = render(<BslFramePreview ready projectId="paper" stop={stop} />);
  fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
  ui.rerender(<BslFramePreview ready={false} projectId="paper" stop={stop} />);
  fireEvent.click(screen.getByRole('button', { name: 'Finish Framing' }));
  expect(stop).toHaveBeenCalledExactlyOnceWith('Framing stopped');
  expect(machineService.previewBslFrame).toHaveBeenCalledExactlyOnceWith('paper', 'rectangular', expect.any(String), undefined);
  expect((await screen.findByRole('button', { name: 'Frame' }) as HTMLButtonElement).disabled).toBe(true);
});

it('reports the driver error and permits another deliberate frame', async () => {
  vi.mocked(machineService.previewBslFrame).mockRejectedValue(new Error('USB disconnected'));
  render(<BslFramePreview ready projectId="paper" stop={vi.fn()} />);
  fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
  expect((await screen.findByRole('alert')).textContent).toContain('USB disconnected');
  expect(screen.getByRole('button', { name: 'Frame' })).toBeDefined();
});

it('frames around the outline of the design when Outline is chosen', async () => {
  vi.mocked(machineService.previewBslFrame).mockResolvedValue();
  render(<BslFramePreview ready projectId="paper" stop={vi.fn()} />);
  fireEvent.click(screen.getByRole('radio', { name: 'Outline' }));
  fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
  expect(machineService.previewBslFrame).toHaveBeenCalledExactlyOnceWith('paper', 'rubber_band', expect.any(String), undefined);
  expect((await screen.findByRole('radio', { name: 'Outline' })).getAttribute('aria-checked')).toBe('true');
});

it('traces the real edges of the design when Trace is chosen', async () => {
  vi.mocked(machineService.previewBslFrame).mockResolvedValue();
  render(<BslFramePreview ready projectId="paper" stop={vi.fn()} />);
  expect(screen.getAllByRole('radio').map(radio => radio.textContent)).toEqual(['Box', 'Outline', 'Trace']);
  fireEvent.click(screen.getByRole('radio', { name: 'Trace' }));
  fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
  expect(machineService.previewBslFrame).toHaveBeenCalledExactlyOnceWith('paper', 'contour', expect.any(String), undefined);
  expect((await screen.findByRole('radio', { name: 'Trace' })).getAttribute('aria-checked')).toBe('true');
});

it('draws Frame and Finish Framing in the default button tone, like the gantry Frame', async () => {
  let finish!: () => void;
  vi.mocked(machineService.previewBslFrame).mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
  const isDefaultTone = (el: HTMLElement) =>
    el.className.includes('bg-bb-surface-2') && !/(^|\s)bg-bb-accent(\s|$)/.test(el.className);
  render(<BslFramePreview ready projectId="paper" stop={vi.fn(async () => { finish(); })} />);
  expect(isDefaultTone(screen.getByRole('button', { name: 'Frame' }))).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
  expect(isDefaultTone(screen.getByRole('button', { name: 'Finish Framing' }))).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Finish Framing' }));
  await screen.findByRole('button', { name: 'Frame' });
});

it('keeps the shape choice open while framing, and shows why the frame could not follow', async () => {
  let finish!: () => void;
  vi.mocked(machineService.previewBslFrame).mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
  const ui = render(<BslFramePreview ready projectId="paper" stop={vi.fn(async () => { finish(); })} />);
  fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
  await screen.findByRole('button', { name: 'Finish Framing' });
  fireEvent.click(screen.getByRole('radio', { name: 'Trace' }));
  expect(useMachineStore.getState().frameMode).toBe('contour');
  act(() => useMachineStore.getState().setFrameNotice('Outside the field'));
  expect(screen.getByRole('alert').textContent).toBe('Outside the field');
  // The panel can close and open again without losing the frame.
  ui.unmount();
  render(<BslFramePreview ready={false} projectId="paper" stop={vi.fn(async () => { finish(); })} />);
  fireEvent.click(screen.getByRole('button', { name: 'Finish Framing' }));
  await screen.findByRole('button', { name: 'Frame' });
  expect(useMachineStore.getState().frameNotice).toBeNull();
});

it('frames only the selection when Selection only is on', async () => {
  vi.mocked(machineService.previewBslFrame).mockResolvedValue();
  useProjectStore.setState({ selectedObjectIds: ['star'] });
  render(<BslFramePreview ready projectId="paper" stop={vi.fn()} />);
  fireEvent.click(screen.getByRole('checkbox', { name: 'Selection only' }));
  fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
  expect(machineService.previewBslFrame)
    .toHaveBeenCalledExactlyOnceWith('paper', 'rectangular', expect.any(String), ['star']);
  await screen.findByRole('button', { name: 'Frame' });
});
