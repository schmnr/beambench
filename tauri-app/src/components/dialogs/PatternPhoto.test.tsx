import { render, fireEvent, screen, cleanup } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { PatternPhoto } from './PatternPhoto';

vi.mock('../../services/cameraFrameAsset', () => ({ cameraFrameAssetUrl: () => 'photo.png' }));
afterEach(cleanup);

it('centers the loupe and the picked pixel on the same zoomed photo coordinates', () => {
  const frame = { handle_id: '1', file_path: '', width_px: 800, height_px: 400, media_type: 'image/png', captured_at: '' };
  const pick = vi.fn();
  render(<PatternPhoto frame={frame} pixels={[]} centre={[400, 200]} onPick={pick} />);
  const photo = screen.getAllByRole('button')[0];
  vi.spyOn(photo, 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 20, 400, 200));
  const point = { clientX: 110, clientY: 120 };
  fireEvent.mouseMove(photo, point);
  expect(screen.getByTestId('camera-loupe').getAttribute('viewBox')).toBe('345.75 195.75 8.5 8.5');
  fireEvent.click(photo, point);
  expect(pick).toHaveBeenCalledWith([350, 200]);
  fireEvent.mouseLeave(photo);
  expect(screen.queryByTestId('camera-loupe')).toBeNull();
});
