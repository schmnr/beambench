import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CameraLiveView } from '../CameraLiveView';
import type { CameraDeviceInfo } from '../../../types/camera';

vi.mock('../../../services/browserCameraCapture', () => ({
  openBrowserCameraMonitor: vi.fn(async () => ({ getVideoTracks: () => [] })),
}));

const device = { camera_id: 'camera-native:1', display_name: 'Made-up camera' } as CameraDeviceInfo;
type FrameVideo = { requestVideoFrameCallback?: (callback: () => void) => number };
const video = HTMLVideoElement.prototype as unknown as FrameVideo;
let presented: Array<() => void> = [];
const present = (frames: number) => {
  for (let frame = 0; frame < frames; frame += 1) presented.shift()?.();
};

beforeEach(() => {
  vi.useFakeTimers();
  presented = [];
  vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue();
  // A webview whose playback quality never counts a camera stream's frames.
  HTMLVideoElement.prototype.getVideoPlaybackQuality = () => ({ totalVideoFrames: 0 }) as VideoPlaybackQuality;
});
afterEach(() => {
  cleanup();
  delete video.requestVideoFrameCallback;
  vi.restoreAllMocks();
  vi.useRealTimers();
});

async function start() {
  render(<CameraLiveView device={device} devices={[device]} />);
  fireEvent.click(screen.getByRole('button', { name: 'Start live view' }));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
}

it('shows the frame rate from the frames the video presents', async () => {
  video.requestVideoFrameCallback = (callback) => presented.push(callback);
  await start();
  present(60);
  await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
  expect(screen.getByText('30 fps')).toBeDefined();

  // No new frame for a whole interval: the stream has stalled.
  await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
  expect(screen.getByText('Waiting for video frames…')).toBeDefined();
});

it('falls back to the playback quality where frames are not reported one by one', async () => {
  let total = 0;
  HTMLVideoElement.prototype.getVideoPlaybackQuality = () => ({ totalVideoFrames: total }) as VideoPlaybackQuality;
  await start();
  total = 50;
  await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
  expect(screen.getByText('25 fps')).toBeDefined();
});

it('stops counting when live view is stopped', async () => {
  video.requestVideoFrameCallback = (callback) => presented.push(callback);
  await start();
  present(3);
  fireEvent.click(screen.getByRole('button', { name: 'Stop live view' }));
  present(1);
  expect(presented).toHaveLength(0);
  expect(screen.getByRole('button', { name: 'Start live view' })).toBeDefined();
});
