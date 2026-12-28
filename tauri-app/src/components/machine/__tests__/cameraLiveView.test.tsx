import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CameraLiveView } from '../CameraLiveView';
import type { CameraDeviceInfo } from '../../../types/camera';

vi.mock('../../../services/browserCameraCapture', () => ({
  openBrowserCameraMonitor: vi.fn(async (_device, _devices, _owner, _mode, player) => {
    await player.play();
    return { getVideoTracks: () => [] };
  }),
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

it('shows the corrected picture when the camera has a saved correction', async () => {
  const { useCameraStore } = await import('../../../stores/cameraStore');
  const { openBrowserCameraMonitor } = await import('../../../services/browserCameraCapture');
  const before = useCameraStore.getState().alignment;
  const drawImage = vi.fn();
  const context = new Proxy({ drawImage } as Record<string, unknown>, {
    get: (target, key: string) => target[key] ?? (target[key] = vi.fn()),
  });
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(context as never);
  // Video a quarter the size of the pictures the correction was made for.
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(800);
  vi.spyOn(HTMLVideoElement.prototype, 'videoHeight', 'get').mockReturnValue(600);
  useCameraStore.setState({
    alignment: {
      image_width_px: 3200,
      image_height_px: 2400,
      image_warp: {
        output_width_px: 2560,
        output_height_px: 2560,
        homography: [1, 0, 0, 0, 1, 0, 0, 0, 1],
        radial_coefficient: 0,
      },
    } as never,
  });
  try {
    await start();

    expect(vi.mocked(openBrowserCameraMonitor).mock.lastCall?.[3]).toEqual({ width: 3200, height: 2400 });
    const picture = screen.getByRole('img', { name: 'Made-up camera' }) as HTMLCanvasElement;
    expect(picture.tagName).toBe('CANVAS');
    expect([picture.width, picture.height]).toEqual([1280, 1280]);
    // Each piece is drawn at the size the correction was made for.
    expect(drawImage).toHaveBeenCalled();
    expect(drawImage.mock.calls[0].slice(1)).toEqual([0, 0, 3200, 2400]);
  } finally {
    cleanup();
    useCameraStore.setState({ alignment: before });
  }
});

it('shows the plain video when it is not shaped like the corrected pictures', async () => {
  const { useCameraStore } = await import('../../../stores/cameraStore');
  const before = useCameraStore.getState().alignment;
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({} as never);
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(1280);
  vi.spyOn(HTMLVideoElement.prototype, 'videoHeight', 'get').mockReturnValue(720);
  useCameraStore.setState({
    alignment: {
      image_width_px: 3200,
      image_height_px: 2400,
      image_warp: {
        output_width_px: 2560, output_height_px: 2560,
        homography: [1, 0, 0, 0, 1, 0, 0, 0, 1], radial_coefficient: 0,
      },
    } as never,
  });
  try {
    await start();
    expect(screen.queryByRole('img')).toBeNull();
    expect(screen.getByLabelText('Made-up camera').tagName).toBe('VIDEO');
  } finally {
    cleanup();
    useCameraStore.setState({ alignment: before });
  }
});

it('shows the work area the way the canvas does when the camera has a saved placement', async () => {
  const { useCameraStore } = await import('../../../stores/cameraStore');
  const { useProjectStore } = await import('../../../stores/projectStore');
  const { makeProject } = await import('../../../test-utils/projectFixtures');
  const before = { camera: useCameraStore.getState().alignment, project: useProjectStore.getState().project };
  const drawImage = vi.fn();
  const rect = vi.fn();
  const context = new Proxy({ drawImage, rect } as Record<string, unknown>, {
    get: (target, key: string) => target[key] ?? (target[key] = vi.fn()),
  });
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(context as never);
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(3200);
  vi.spyOn(HTMLVideoElement.prototype, 'videoHeight', 'get').mockReturnValue(2400);
  useProjectStore.setState({ project: makeProject({
    workspace: { ...makeProject().workspace, bed_width_mm: 150, bed_height_mm: 100 },
  }) });
  useCameraStore.setState({
    alignment: {
      image_width_px: 3200,
      image_height_px: 2400,
      transform: { scale: 0.1, rotation_deg: 0, translation_x: -20, translation_y: -30 },
      image_warp: {
        output_width_px: 2560, output_height_px: 2560,
        homography: [1, 0, 0, 0, 1, 0, 0, 0, 1], radial_coefficient: 0,
      },
    } as never,
  });
  const previous = useCameraStore.getState();
  try {
    await start();
    const picture = screen.getByRole('img', { name: 'Made-up camera' }) as HTMLCanvasElement;
    // Shaped like the work area, not like the whole camera picture.
    expect([picture.width, picture.height]).toEqual([1280, 853]);
    expect(rect).toHaveBeenCalledWith(0, 0, 1280, 1280 * 100 / 150);
    expect(drawImage.mock.calls[0].slice(1)).toEqual([0, 0, 3200, 2400]);
    const proposed = { ...previous.alignment!, transform: { ...previous.alignment!.transform, translation_x: 43 } };
    act(() => useCameraStore.setState({
      overlayState: { selected_camera_id: device.camera_id, frame: { handle_id: 'current' } } as never,
      alignmentPreview: { frameId: 'current', alignment: proposed },
    }));
    expect(context.translate).toHaveBeenCalledWith(43, proposed.transform.translation_y);
    act(() => useCameraStore.setState({ alignmentPreview: null }));
    expect(context.translate).toHaveBeenLastCalledWith(previous.alignment!.transform.translation_x, previous.alignment!.transform.translation_y);
  } finally {
    cleanup();
    useCameraStore.setState({ alignmentPreview: previous.alignmentPreview, overlayState: previous.overlayState });
    useCameraStore.setState({ alignment: before.camera });
    useProjectStore.setState({ project: before.project });
  }
});
