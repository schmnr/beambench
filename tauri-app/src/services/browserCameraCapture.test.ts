import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
// Load the focus dependencies during collection so a cold module graph on
// Windows cannot time out a test and leave the next one with partial imports.
import { withFocusCamera } from '../components/machine/bslUi';
import { captureBslFocusFrame, useCameraStore } from '../stores/cameraStore';
import {
  captureBrowserCameraFrame,
  disposeBrowserCameraSession,
  findVideoInput,
  normalizeCameraLabel,
  openBrowserCameraMonitor,
  resolveBrowserVideoInput,
} from './browserCameraCapture';
import type { CameraDeviceInfo } from '../types/camera';

const cameraDevice = (displayName: string, cameraId = `native:${displayName}`): CameraDeviceInfo => ({
  camera_id: cameraId,
  display_name: displayName,
  backend_kind: 'native',
  available: true,
  width_px: 0,
  height_px: 0,
  status_text: 'Ready',
});

const mediaDevice = (label: string, deviceId: string): MediaDeviceInfo => ({
  deviceId,
  groupId: '',
  kind: 'videoinput',
  label,
  toJSON: () => ({}),
});

const mediaStream = (stop = vi.fn()): MediaStream => ({
  getTracks: () => [{ stop, readyState: 'live' } as unknown as MediaStreamTrack],
}) as unknown as MediaStream;

describe('browserCameraCapture', () => {
  beforeEach(() => {
    Object.defineProperty(navigator, 'mediaDevices', {
      configurable: true,
      value: {
        enumerateDevices: vi.fn(),
        getUserMedia: vi.fn(),
      },
    });
    vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
    Object.defineProperty(HTMLVideoElement.prototype, 'videoWidth', {
      configurable: true,
      get: () => 1280,
    });
    Object.defineProperty(HTMLVideoElement.prototype, 'videoHeight', {
      configurable: true,
      get: () => 720,
    });
    Object.defineProperty(HTMLVideoElement.prototype, 'readyState', {
      configurable: true,
      get: () => HTMLMediaElement.HAVE_METADATA,
    });
    Object.defineProperty(HTMLVideoElement.prototype, 'requestVideoFrameCallback', {
      configurable: true,
      value: (callback: () => void) => {
        queueMicrotask(callback);
        return 1;
      },
    });
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
      drawImage: vi.fn(),
    } as unknown as CanvasRenderingContext2D);
    vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation((callback) => {
      callback({
        arrayBuffer: async () => new Uint8Array([1, 2, 3]).buffer,
      } as Blob);
    });
  });

  afterEach(() => {
    disposeBrowserCameraSession();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('can capture decoded pixels even without a visible video presentation', async () => {
    vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    vi.spyOn(HTMLVideoElement.prototype, 'readyState', 'get').mockReturnValue(HTMLMediaElement.HAVE_CURRENT_DATA);
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice('Camera', 'bsl')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream());
    const result = await captureBrowserCameraFrame(cameraDevice('Camera'));
    expect(result).toMatchObject({ widthPx: 1280, heightPx: 720 });
  });

  it('releases the selected live camera when another operation needs it', async () => {
    const camera = cameraDevice('Camera');
    const stop = vi.fn();
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice('Camera', 'bsl')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream(stop));
    const owner = new AbortController();
    await openBrowserCameraMonitor(camera, [camera], owner);
    disposeBrowserCameraSession();
    expect(owner.signal.aborted).toBe(true);
    expect(stop).toHaveBeenCalledTimes(1);
  });

  it('never requests the default camera if live view stops while finding a missing input', async () => {
    const camera = cameraDevice('Camera');
    const owner = new AbortController();
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([]);
    const opening = openBrowserCameraMonitor(camera, [camera], owner);
    owner.abort();
    await expect(opening).rejects.toMatchObject({ name: 'AbortError' });
    expect(navigator.mediaDevices.getUserMedia).not.toHaveBeenCalled();
  });

  it.each([2, 3])('stops looking up a camera when cancelled during enumeration %i', async (attempt) => {
    const camera = cameraDevice('Camera');
    const owner = new AbortController();
    const stop = vi.fn();
    const enumerate = vi.mocked(navigator.mediaDevices.enumerateDevices);
    enumerate.mockImplementation(async () => {
      if (enumerate.mock.calls.length === attempt) owner.abort();
      return [];
    });
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream(stop));
    await expect(openBrowserCameraMonitor(camera, [camera], owner)).rejects.toMatchObject({ name: 'AbortError' });
    expect(enumerate).toHaveBeenCalledTimes(attempt);
    expect(stop).toHaveBeenCalledOnce();
  });

  it('opens live view in the sensor mode the correction was made for', async () => {
    const camera = cameraDevice('Camera');
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice('Camera', 'bsl')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream(vi.fn()));
    await openBrowserCameraMonitor(camera, [camera], new AbortController(), { width: 3264, height: 2448 });
    expect(vi.mocked(navigator.mediaDevices.getUserMedia).mock.lastCall?.[0]).toMatchObject({
      video: { width: { exact: 3264 }, height: { exact: 2448 }, resizeMode: { exact: 'none' } },
    });
  });

  it('opens live view in a mode of the same shape when the camera lacks that exact size', async () => {
    const camera = cameraDevice('Camera');
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice('Camera', 'bsl')]);
    vi.mocked(navigator.mediaDevices.getUserMedia)
      .mockRejectedValueOnce(Object.assign(new Error('no such mode'), { name: 'OverconstrainedError' }))
      .mockResolvedValue(mediaStream(vi.fn()));
    await openBrowserCameraMonitor(camera, [camera], new AbortController(), { width: 3264, height: 2448 });
    expect(vi.mocked(navigator.mediaDevices.getUserMedia).mock.lastCall?.[0]).toMatchObject({
      video: { width: { ideal: 1280 }, height: { ideal: 960 } },
    });
  });

  it('stops a late video stream when the view closes during camera startup', async () => {
    const camera = cameraDevice('Camera');
    const owner = new AbortController();
    const stop = vi.fn();
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice('Camera', 'bsl')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockImplementation(async () => {
      owner.abort();
      return mediaStream(stop);
    });
    await expect(openBrowserCameraMonitor(camera, [camera], owner)).rejects.toThrow();
    expect(stop).toHaveBeenCalledTimes(1);
  });

  it('normalizes camera labels with unicode and punctuation preserved where useful', () => {
    expect(normalizeCameraLabel('Caméra Élite HD (046D:085C)')).toBe('camera elite hd 046d 085c');
    expect(normalizeCameraLabel('カメラ Pro')).toBe('カメラ pro');
  });

  it('matches selected native cameras against browser video input labels', async () => {
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([
      mediaDevice('MacBook Pro Camera', 'macbook'),
      mediaDevice('Logitech C922 Pro Stream Webcam (046d:085c)', 'c922'),
    ]);

    const match = await findVideoInput(cameraDevice('C922 Pro Stream Webcam'));

    expect(match?.deviceId).toBe('c922');
  });

  it('translates permission denial into an actionable message', async () => {
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockRejectedValue(
      new DOMException('denied', 'NotAllowedError'),
    );

    await expect(resolveBrowserVideoInput(cameraDevice('C922 Pro Stream Webcam'))).rejects.toThrow(
      '[camera_permission_denied] Camera permission denied. Enable camera access for Beam Bench in your operating system privacy settings, then try again.',
    );
  });

  it('matches duplicate camera models to distinct browser inputs', async () => {
    const first = cameraDevice('C922 Pro Stream Webcam', 'camera-native:c922-a');
    const second = cameraDevice('C922 Pro Stream Webcam', 'camera-native:c922-b');
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([
      mediaDevice('C922 Pro Stream Webcam', 'c922-first'),
      mediaDevice('C922 Pro Stream Webcam', 'c922-second'),
    ]);

    const firstMatch = await findVideoInput(first, [first, second]);
    const secondMatch = await findVideoInput(second, [first, second]);

    expect(firstMatch?.deviceId).toBe('c922-first');
    expect(secondMatch?.deviceId).toBe('c922-second');
  });

  it('translates missing camera errors into an actionable message', async () => {
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockRejectedValue(
      new DOMException('not found', 'NotFoundError'),
    );

    await expect(resolveBrowserVideoInput(cameraDevice('C922 Pro Stream Webcam'))).rejects.toThrow(
      '[camera_not_found] Camera not found. Check that it is connected, then try again.',
    );
  });

  it('times out if getUserMedia does not resolve', async () => {
    vi.useFakeTimers();
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockReturnValue(new Promise(() => {}));

    const result = resolveBrowserVideoInput(cameraDevice('C922 Pro Stream Webcam'));
    const expectation = expect(result).rejects.toThrow(
      'Timed out waiting for camera access. Check the camera connection and try again.',
    );
    await vi.advanceTimersByTimeAsync(8000);

    await expectation;
  });

  it('stops a camera stream that arrives after the access timeout', async () => {
    vi.useFakeTimers();
    const stop = vi.fn();
    let provideStream!: (stream: MediaStream) => void;
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockReturnValue(new Promise((resolve) => {
      provideStream = resolve;
    }));

    const result = resolveBrowserVideoInput(cameraDevice('C922 Pro Stream Webcam'));
    const expectation = expect(result).rejects.toThrow('Timed out waiting for camera access');
    await vi.advanceTimersByTimeAsync(8000);
    await expectation;

    provideStream(mediaStream(stop));
    await vi.runAllTimersAsync();
    expect(stop).toHaveBeenCalledTimes(1);
  });

  it('uses the only available browser camera when labels do not match', async () => {
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([
      mediaDevice('Unexpected Camera Label', 'single-camera'),
    ]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream());

    const resolvedDevice = await resolveBrowserVideoInput(cameraDevice('C922 Pro Stream Webcam'));

    expect(resolvedDevice.deviceId).toBe('single-camera');
    expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledWith({
      audio: false,
      video: {
        height: { ideal: 720 },
        width: { ideal: 1280 },
      },
    });
  });

  it('fails clearly when multiple browser cameras exist but none match the selected native camera', async () => {
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([
      mediaDevice('MacBook Pro Camera', 'macbook'),
      mediaDevice('iPhone Camera', 'iphone'),
    ]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream());

    await expect(resolveBrowserVideoInput(cameraDevice('C922 Pro Stream Webcam'))).rejects.toThrow(
      'Could not match "C922 Pro Stream Webcam" to an available browser camera.',
    );
  });

  it('reuses a warm camera session for consecutive captures', async () => {
    const stop = vi.fn();
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([
      mediaDevice('C922 Pro Stream Webcam', 'c922'),
    ]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream(stop));

    const firstStages: string[] = [];
    const secondStages: string[] = [];
    const first = await captureBrowserCameraFrame(cameraDevice('C922 Pro Stream Webcam'), undefined, {
      onStage: (stage) => firstStages.push(stage),
    });
    const second = await captureBrowserCameraFrame(cameraDevice('C922 Pro Stream Webcam'), undefined, {
      onStage: (stage) => secondStages.push(stage),
    });

    expect(first).toMatchObject({ widthPx: 1280, heightPx: 720, mediaType: 'image/png' });
    expect(second).toMatchObject({ widthPx: 1280, heightPx: 720, mediaType: 'image/png' });
    expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledTimes(1);
    expect(firstStages).toEqual(expect.arrayContaining(['resolving', 'opening', 'warming', 'capturing', 'encoding']));
    expect(secondStages).toEqual(expect.arrayContaining(['resolving', 'warming', 'capturing', 'encoding']));
    expect(stop).not.toHaveBeenCalled();

    disposeBrowserCameraSession();
    expect(stop).toHaveBeenCalledTimes(1);
  });

  describe('whole picture', () => {
    const camera = cameraDevice('Falcon Camera');

    const openCamera = (width: number, height: number, applyConstraints = vi.fn().mockResolvedValue(undefined)) => {
      const track = {
        stop: vi.fn(),
        readyState: 'live',
        applyConstraints,
        getCapabilities: () => ({ width: { min: 1, max: width }, height: { min: 1, max: height } }),
      } as unknown as MediaStreamTrack;
      vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice('Falcon Camera', 'falcon')]);
      vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue({
        getTracks: () => [track],
        getVideoTracks: () => [track],
      } as unknown as MediaStream);
      return applyConstraints;
    };

    it('switches a 4:3 camera from the widescreen picture to all it sees', async () => {
      const apply = openCamera(2592, 1944);
      await captureBrowserCameraFrame(camera, [camera], { wholePicture: true });
      expect(apply).toHaveBeenCalledExactlyOnceWith({
        width: { exact: 2592 }, height: { exact: 1944 }, resizeMode: { exact: 'none' },
      });
      expect(apply.mock.invocationCallOrder[0])
        .toBeLessThan(vi.mocked(HTMLMediaElement.prototype.play).mock.invocationCallOrder[0]!);
    });

    it.each([[1920, 1080], [3840, 2160], [1280, 720]])('leaves a widescreen %i x %i camera alone', async (width, height) => {
      const apply = openCamera(width, height);
      await captureBrowserCameraFrame(camera, [camera], { wholePicture: true });
      expect(apply).not.toHaveBeenCalled();
    });

    it('leaves the size alone when the whole picture is not asked for', async () => {
      const apply = openCamera(2592, 1944);
      await captureBrowserCameraFrame(camera, [camera]);
      expect(apply).not.toHaveBeenCalled();
    });

    it('keeps the widescreen picture when the camera refuses the larger one', async () => {
      const apply = openCamera(1920, 1200, vi.fn().mockRejectedValue(new DOMException('no', 'OverconstrainedError')));
      await expect(captureBrowserCameraFrame(camera, [camera], { wholePicture: true })).resolves
        .toMatchObject({ widthPx: 1280, heightPx: 720 });
      expect(apply).toHaveBeenCalledOnce();
      expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledOnce();
    });

    it('stops waiting for a camera that never answers and goes back to the widescreen picture', async () => {
      vi.useFakeTimers();
      openCamera(2592, 1944, vi.fn().mockReturnValue(new Promise(() => {})));
      const stream = await navigator.mediaDevices.getUserMedia();
      const capture = captureBrowserCameraFrame(camera, [camera], { wholePicture: true });
      await vi.advanceTimersByTimeAsync(8000);
      await expect(capture).resolves.toMatchObject({ widthPx: 1280, heightPx: 720 });
      expect(stream.getTracks()[0]!.stop).toHaveBeenCalledOnce();
    });

    it('goes back to the widescreen picture when the larger one does not start', async () => {
      const apply = openCamera(2592, 1944);
      vi.mocked(HTMLMediaElement.prototype.play).mockRejectedValueOnce(new Error('stalled'));
      await expect(captureBrowserCameraFrame(camera, [camera], { wholePicture: true })).resolves
        .toMatchObject({ widthPx: 1280, heightPx: 720 });
      expect(apply).toHaveBeenCalledOnce();
      expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledTimes(2);
    });
  });

  it('keeps one focus stream through long lift moves, then releases it without changing snapshot expiry', async () => {
    vi.useFakeTimers();
    const device = cameraDevice('LP-OCM-G160U2C-J');
    const stop = vi.fn();
    const draw = vi.fn();
    vi.mocked(HTMLCanvasElement.prototype.getContext).mockReturnValue({ drawImage: draw } as unknown as CanvasRenderingContext2D);
    Object.defineProperty(HTMLVideoElement.prototype, 'videoWidth', { configurable: true, get: () => 3264 });
    Object.defineProperty(HTMLVideoElement.prototype, 'videoHeight', { configurable: true, get: () => 2448 });
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice(device.display_name, 'g3')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream(stop));

    await withFocusCamera(async () => {
      const run = useCameraStore.getState().focusRun!;
      const read = () => captureBslFocusFrame(device, [device], run);
      await read();
      await vi.advanceTimersByTimeAsync(42_000);
      expect(draw).toHaveBeenCalledTimes(1);
      await expect(captureBrowserCameraFrame(device)).rejects.toThrow('already in use');
      await expect(withFocusCamera(vi.fn())).rejects.toThrow('busy');
      await read();
      await vi.advanceTimersByTimeAsync(81_000);
      expect(draw).toHaveBeenCalledTimes(2);
      await read();
      expect(draw).toHaveBeenCalledTimes(3);
      expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledTimes(1);
      expect(stop).not.toHaveBeenCalled();
    });
    expect(stop).toHaveBeenCalledTimes(1);
    expect(useCameraStore.getState().focusRun).toBeNull();

    await captureBrowserCameraFrame(device);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(stop).toHaveBeenCalledTimes(2);
  });

  it('closes the focus stream on failure and ignores camera access arriving after Stop', async () => {
    const device = cameraDevice('Camera');
    const stop = vi.fn();
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice('Camera', 'g3')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream(stop));
    const read = () => captureBrowserCameraFrame(device, [device], { focusRun: useCameraStore.getState().focusRun! });
    await expect(withFocusCamera(async () => {
      await read();
      throw new Error('Stopped');
    })).rejects.toThrow('Stopped');
    expect(stop).toHaveBeenCalledTimes(1);

    let provide!: (stream: MediaStream) => void;
    let pending!: ReturnType<typeof read>;
    await withFocusCamera(async () => {
      await new Promise<void>((opening) => {
        vi.mocked(navigator.mediaDevices.getUserMedia).mockImplementationOnce(() => new Promise((resolve) => {
          provide = resolve;
          opening();
        }));
        pending = read();
      });
    });
    provide(mediaStream(stop));
    await expect(pending).rejects.toMatchObject({ name: 'AbortError' });
    expect(stop).toHaveBeenCalledTimes(2);
    expect(useCameraStore.getState().focusRun).toBeNull();
  });

  it('reopens the same camera for a different sensor mode and rejects substituted frames', async () => {
    const device = cameraDevice('LP-OCM-G160U2C-J');
    const stop = vi.fn();
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice(device.display_name, 'bsl')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockResolvedValue(mediaStream(stop));
    await captureBrowserCameraFrame(device);
    const size = { width: 3264, height: 2448, native: true };
    await expect(captureBrowserCameraFrame(device, [device], { size })).rejects.toThrow();
    expect(navigator.mediaDevices.getUserMedia).toHaveBeenLastCalledWith({
      audio: false,
      video: {
        deviceId: { exact: 'bsl' }, width: { exact: 3264 }, height: { exact: 2448 },
        resizeMode: { exact: 'none' },
      },
    });
    expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledTimes(2);
    expect(stop).toHaveBeenCalledTimes(2);
  });

  it('rejects native BSL sensor mode when OverconstrainedError occurs without falling back', async () => {
    const device = cameraDevice('LP-OCM-G160U2C-J');
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([mediaDevice(device.display_name, 'bsl')]);
    vi.mocked(navigator.mediaDevices.getUserMedia).mockRejectedValueOnce(
      Object.assign(new Error('overconstrained'), { name: 'OverconstrainedError' }),
    );
    await expect(
      captureBrowserCameraFrame(device, [device], { size: { width: 3264, height: 2448, native: true } }),
    ).rejects.toThrow(/3264/);
    expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledTimes(1);
  });

  it('falls back to default constraints on OverconstrainedError for non-native saved sizes', async () => {
    const device = cameraDevice('C922 Pro Stream Webcam');
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([
      mediaDevice('C922 Pro Stream Webcam', 'c922'),
    ]);
    vi.mocked(navigator.mediaDevices.getUserMedia)
      .mockRejectedValueOnce(Object.assign(new Error('exact rejected'), { name: 'OverconstrainedError' }))
      .mockResolvedValueOnce(mediaStream());

    const result = await captureBrowserCameraFrame(device, [device], {
      size: { width: 1920, height: 1080, native: false },
    });

    expect(result).toMatchObject({ widthPx: 1280, heightPx: 720, mediaType: 'image/png' });
    expect(navigator.mediaDevices.getUserMedia).toHaveBeenNthCalledWith(1, {
      audio: false,
      video: {
        deviceId: { exact: 'c922' },
        width: { exact: 1920 },
        height: { exact: 1080 },
      },
    });
    expect(navigator.mediaDevices.getUserMedia).toHaveBeenNthCalledWith(2, {
      audio: false,
      video: {
        deviceId: { exact: 'c922' },
        width: { ideal: 1280 },
        height: { ideal: 720 },
      },
    });
  });

  it('retries once when a camera is temporarily busy', async () => {
    vi.mocked(navigator.mediaDevices.enumerateDevices).mockResolvedValue([
      mediaDevice('C922 Pro Stream Webcam', 'c922'),
    ]);
    vi.mocked(navigator.mediaDevices.getUserMedia)
      .mockRejectedValueOnce(new DOMException('busy', 'NotReadableError'))
      .mockResolvedValueOnce(mediaStream());
    const stages: string[] = [];

    await expect(captureBrowserCameraFrame(cameraDevice('C922 Pro Stream Webcam'), undefined, {
      onStage: (stage) => stages.push(stage),
    })).resolves.toMatchObject({ widthPx: 1280, heightPx: 720 });

    expect(navigator.mediaDevices.getUserMedia).toHaveBeenCalledTimes(2);
    expect(stages).toContain('retrying');
  });
});
