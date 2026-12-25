import '@testing-library/jest-dom/vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import '../../../i18n';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import { makeMachineStatus } from '../../../test-utils/projectFixtures';
import { OverrideControls } from '../OverrideControls';

const flush = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const slider = (name: string) => screen.getByRole('slider', { name });
const button = (row: string, name: string) =>
  within(screen.getByRole('group', { name: row })).getByRole('button', { name });

describe('override sliders', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(machineService, 'setFeedOverride').mockResolvedValue(undefined);
    vi.spyOn(machineService, 'setSpindleOverride').mockResolvedValue(undefined);
    useMachineStore.setState({ machineStatus: makeMachineStatus({ feed_override: 100, spindle_override: 100 }) });
    render(<OverrideControls />);
  });
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('sends nothing while dragging, then moves the laser on release', async () => {
    const power = slider('Power');
    fireEvent.pointerDown(power);
    fireEvent.change(power, { target: { value: '180' } });
    fireEvent.change(power, { target: { value: '88' } });
    await flush(500);
    expect(machineService.setSpindleOverride).not.toHaveBeenCalled();
    expect(within(screen.getByRole('group', { name: 'Power' })).getByText('88%')).toBeTruthy();
    fireEvent.pointerUp(power);
    await flush(500);
    expect(vi.mocked(machineService.setSpindleOverride).mock.calls.flat()).toEqual(['decrease_10', 'decrease_1', 'decrease_1']);
    expect(machineService.setFeedOverride).not.toHaveBeenCalled();
    expect(power).toHaveValue('88');
  });

  it('snaps a drag to 100%, but lets the arrow keys leave it', async () => {
    const feed = slider('Feed');
    fireEvent.pointerDown(feed);
    fireEvent.change(feed, { target: { value: '102' } });
    expect(feed).toHaveValue('100');
    fireEvent.pointerUp(feed);
    await flush(200);
    expect(machineService.setFeedOverride).not.toHaveBeenCalled();
    fireEvent.change(feed, { target: { value: '101' } });
    fireEvent.keyUp(feed, { key: 'ArrowRight' });
    await flush(200);
    expect(machineService.setFeedOverride).toHaveBeenCalledExactlyOnceWith('increase_1');
  });

  it('drops an interrupted drag', async () => {
    const power = slider('Power');
    fireEvent.pointerDown(power);
    fireEvent.change(power, { target: { value: '190' } });
    fireEvent.blur(power);
    await flush(500);
    expect(machineService.setSpindleOverride).not.toHaveBeenCalled();
    expect(power).toHaveValue('100');
  });

  it('steps 1% per click, keeps going while held, and stops on release', async () => {
    const plus = button('Feed', '+1%');
    fireEvent.pointerDown(plus, { button: 0 });
    fireEvent.pointerUp(plus);
    fireEvent.click(plus, { detail: 1 });
    await flush(300);
    expect(slider('Feed')).toHaveValue('101');
    fireEvent.pointerDown(plus, { button: 0 });
    for (let i = 0; i < 25; i += 1) await flush(40);
    fireEvent.pointerUp(plus);
    const held = Number((slider('Feed') as HTMLInputElement).value);
    expect(held).toBeGreaterThan(105);
    await flush(1000);
    expect(slider('Feed')).toHaveValue(String(held));
    fireEvent.click(button('Feed', '-1%'), { detail: 0 });
    await flush(100);
    expect(slider('Feed')).toHaveValue(String(held - 1));
  });

  it('turns off the step button at each end', () => {
    act(() => useMachineStore.setState({ machineStatus: makeMachineStatus({ feed_override: 200, spindle_override: 10 }) }));
    expect(button('Feed', '+1%')).toBeDisabled();
    expect(button('Feed', '-1%')).toBeEnabled();
    expect(button('Power', '-1%')).toBeDisabled();
  });
});
