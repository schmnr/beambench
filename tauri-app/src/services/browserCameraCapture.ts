import i18n from '../i18n';
import type { CameraDeviceInfo } from '../types/camera';

export interface BrowserCameraFrame {
  imageData: Uint8Array;
  widthPx: number;
  heightPx: number;
  mediaType: string;
}

const GET_USER_MEDIA_TIMEOUT_MS = 8000;
const VIDEO_READY_TIMEOUT_MS = 8000;
const CAMERA_SESSION_IDLE_TIMEOUT_MS = 30_000;
const FALLBACK_WARMUP_MS = 180;
const WARMUP_FRAME_COUNT = 2;
const CAMERA_LABEL_STOP_WORDS = new Set(['camera', 'webcam', 'video', 'usb', 'hd']);
const CAMERA_PERMISSION_DENIED_MESSAGE =
  '[camera_permission_denied] Camera permission denied. Enable camera access for Beam Bench in your operating system privacy settings, then try again.';
const CAMERA_NOT_FOUND_MESSAGE =
  '[camera_not_found] Camera not found. Check that it is connected, then try again.';
const CAMERA_BUSY_MESSAGE = 'Camera is already in use by another app. Close the other app, then try again.';
const CAMERA_STREAM_TIMEOUT_MESSAGE = 'Timed out waiting for camera access. Check the camera connection and try again.';

export type BrowserCameraCaptureStage =
  | 'resolving'
  | 'opening'
  | 'warming'
  | 'capturing'
  | 'encoding'
  | 'retrying';

export interface CameraCaptureSize {
  width: number;
  height: number;
  native: boolean;
}

interface BrowserCameraCaptureOptions {
  size?: CameraCaptureSize;
  /** Without a size: show all a 4:3 camera sees, not the widescreen part of it. */
  wholePicture?: boolean;
  /** New frames to let pass before the capture, so it shows the scene as it is now. */
  settleFrames?: number;
  /** The focus operation owns this stream until it ends, including during lift travel. */
  focusRun?: AbortSignal;
  onStage?: (stage: BrowserCameraCaptureStage) => void;
}

interface BrowserCameraSession {
  deviceId: string;
  size?: CameraCaptureSize;
  wholePicture: boolean;
  stream: MediaStream;
  video: HTMLVideoElement;
  focusRun?: AbortSignal;
  idleTimer: ReturnType<typeof setTimeout> | null;
}

let activeSession: BrowserCameraSession | null = null;
let monitorOwner: AbortController | null = null;

export const normalizeCameraLabel = (value: string) => value
  .normalize('NFKD')
  .toLowerCase()
  .replace(/\p{Mark}/gu, '')
  .replace(/[^\p{Letter}\p{Number}]+/gu, ' ')
  .trim();

const compactCameraLabel = (value: string) => normalizeCameraLabel(value).replace(/\s+/g, '');

const cameraLabelTokens = (value: string) => normalizeCameraLabel(value)
  .split(/\s+/)
  .filter((token) => token.length > 1 && !CAMERA_LABEL_STOP_WORDS.has(token));

const cameraLabelScore = (target: string, candidate: string): number => {
  const targetCompact = compactCameraLabel(target);
  const candidateCompact = compactCameraLabel(candidate);
  if (!targetCompact || !candidateCompact) return 0;
  if (targetCompact === candidateCompact) return 100;
  if (candidateCompact.includes(targetCompact) || targetCompact.includes(candidateCompact)) return 80;

  const targetTokens = cameraLabelTokens(target);
  const candidateTokens = cameraLabelTokens(candidate);
  if (targetTokens.length === 0 || candidateTokens.length === 0) return 0;

  const matchedTokens = targetTokens.filter((targetToken) =>
    candidateTokens.some((candidateToken) =>
      candidateToken.includes(targetToken) || targetToken.includes(candidateToken),
    ),
  );
  const requiredMatches = Math.min(2, targetTokens.length);
  return matchedTokens.length >= requiredMatches ? 40 + matchedTokens.length : 0;
};

const cameraErrorName = (error: unknown): string | null => {
  if (!error || typeof error !== 'object' || !('name' in error)) return null;
  return String((error as { name?: unknown }).name);
};

const translateCameraError = (error: unknown): Error | null => {
  const name = cameraErrorName(error);
  if (name === 'NotAllowedError' || name === 'SecurityError') {
    return new Error(CAMERA_PERMISSION_DENIED_MESSAGE);
  }
  if (name === 'NotFoundError' || name === 'OverconstrainedError') {
    return new Error(CAMERA_NOT_FOUND_MESSAGE);
  }
  if (name === 'NotReadableError' || name === 'AbortError') {
    return new Error(CAMERA_BUSY_MESSAGE);
  }
  return null;
};

const stopStream = (stream: MediaStream) => {
  for (const track of stream.getTracks()) {
    track.stop();
  }
};

const clearSessionIdleTimer = (session: BrowserCameraSession) => {
  if (session.idleTimer !== null) {
    clearTimeout(session.idleTimer);
    session.idleTimer = null;
  }
};

export const disposeBrowserCameraSession = () => {
  monitorOwner?.abort();
  monitorOwner = null;
  const session = activeSession;
  activeSession = null;
  if (!session) return;
  clearSessionIdleTimer(session);
  stopStream(session.stream);
  session.video.pause();
  session.video.srcObject = null;
};

const scheduleSessionDisposal = (session: BrowserCameraSession) => {
  clearSessionIdleTimer(session);
  session.idleTimer = setTimeout(() => {
    if (activeSession === session) {
      disposeBrowserCameraSession();
    }
  }, CAMERA_SESSION_IDLE_TIMEOUT_MS);
};

const sessionIsLive = (session: BrowserCameraSession) =>
  session.stream.getTracks().some((track) => track.readyState !== 'ended');

const waitForVideoReady = (video: HTMLVideoElement) => new Promise<void>((resolve, reject) => {
  let settled = false;

  const cleanup = () => {
    window.clearTimeout(timeout);
    video.removeEventListener('loadedmetadata', finish);
    video.removeEventListener('canplay', finish);
    video.removeEventListener('error', fail);
  };

  const finish = () => {
    if (settled || video.videoWidth <= 0 || video.videoHeight <= 0) return;
    settled = true;
    cleanup();
    resolve();
  };

  const fail = () => {
    if (settled) return;
    settled = true;
    cleanup();
    reject(new Error(i18n.t('errors.camera.stream_failed')));
  };

  const timeout = window.setTimeout(() => {
    if (settled) return;
    settled = true;
    cleanup();
    reject(new Error(i18n.t('errors.camera.frame_timeout')));
  }, VIDEO_READY_TIMEOUT_MS);

  if (video.readyState >= HTMLMediaElement.HAVE_METADATA && video.videoWidth > 0) {
    finish();
    return;
  }

  video.addEventListener('loadedmetadata', finish);
  video.addEventListener('canplay', finish);
  video.addEventListener('error', fail);
});

const startVideoPlayback = async (video: HTMLVideoElement) => {
  let timeout: number | undefined;
  try {
    await Promise.race([
      video.play(),
      new Promise<never>((_, reject) => {
        timeout = window.setTimeout(() => {
          reject(new Error(i18n.t('errors.camera.preview_timeout')));
        }, VIDEO_READY_TIMEOUT_MS);
      }),
    ]);
  } finally {
    if (timeout !== undefined) window.clearTimeout(timeout);
  }
};

const waitForWarmupFrames = async (video: HTMLVideoElement, frameCount = WARMUP_FRAME_COUNT) => {
  const frameVideo = video as HTMLVideoElement & {
    requestVideoFrameCallback?: (callback: () => void) => number;
  };
  // A hidden webview can decode without presenting a frame. Only use the
  // timed fallback if pixels are actually available after the warmup.
  if (document.hidden) {
    await new Promise<void>((resolve) => window.setTimeout(resolve, FALLBACK_WARMUP_MS));
    if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA || !video.videoWidth || !video.videoHeight) {
      throw new Error(i18n.t('errors.camera.warmup_timeout'));
    }
    return;
  }
  if (typeof frameVideo.requestVideoFrameCallback !== 'function') {
    await new Promise<void>((resolve) => window.setTimeout(resolve, FALLBACK_WARMUP_MS));
    return;
  }

  for (let frame = 0; frame < frameCount; frame += 1) {
    await new Promise<void>((resolve, reject) => {
      let settled = false;
      const timeout = window.setTimeout(() => {
        if (settled) return;
        settled = true;
        reject(new Error(i18n.t('errors.camera.warmup_timeout')));
      }, VIDEO_READY_TIMEOUT_MS);
      frameVideo.requestVideoFrameCallback?.(() => {
        if (settled) return;
        settled = true;
        window.clearTimeout(timeout);
        resolve();
      });
    });
  }
};

const encodeCanvasPng = (canvas: HTMLCanvasElement) => new Promise<Uint8Array>((resolve, reject) => {
  canvas.toBlob((blob) => {
    if (!blob) {
      reject(new Error(i18n.t('errors.camera.encode_failed')));
      return;
    }
    blob.arrayBuffer()
      .then((buffer) => resolve(new Uint8Array(buffer)))
      .catch(() => reject(new Error(i18n.t('errors.camera.encode_failed'))));
  }, 'image/png');
});

const listVideoInputs = async (): Promise<MediaDeviceInfo[]> => {
  const devices = await navigator.mediaDevices.enumerateDevices();
  return devices.filter((candidate) => candidate.kind === 'videoinput');
};

export const findVideoInput = async (
  device: CameraDeviceInfo,
  cameraDevices: CameraDeviceInfo[] = [device],
): Promise<MediaDeviceInfo | null> => {
  const videoInputs = await listVideoInputs();
  const matches = videoInputs
    .map((candidate, index) => ({
      candidate,
      index,
      score: cameraLabelScore(device.display_name, candidate.label),
    }))
    .filter((match) => match.score > 0)
    .sort((left, right) => right.score - left.score || left.index - right.index);
  if (matches.length === 0) {
    return null;
  }

  const normalizedName = normalizeCameraLabel(device.display_name);
  const matchingCameras = cameraDevices.filter(
    (candidate) => candidate.backend_kind === 'native'
      && normalizeCameraLabel(candidate.display_name) === normalizedName,
  );
  const occurrence = matchingCameras.findIndex(
    (candidate) => candidate.camera_id === device.camera_id,
  );
  return matches[Math.max(occurrence, 0)]?.candidate ?? null;
};

const describeVideoInputs = (videoInputs: MediaDeviceInfo[]): string =>
  videoInputs.map((candidate) => candidate.label || candidate.deviceId || 'Unnamed camera').join(', ');

const requestCameraStream = async (
  browserDeviceId?: string, size?: CameraCaptureSize, aspectRatio = 16 / 9,
) => {
  let timedOut = false;
  let timeoutHandle: number | undefined;
  const streamPromise = navigator.mediaDevices.getUserMedia({
    audio: false,
    video: {
      ...(browserDeviceId && { deviceId: { exact: browserDeviceId } }),
      width: size ? { exact: size.width } : { ideal: 1280 },
      height: size ? { exact: size.height } : { ideal: Math.round(1280 / aspectRatio) },
      ...(size?.native && { resizeMode: { exact: 'none' } }),
    },
  }).then((stream) => {
    if (timedOut) {
      stopStream(stream);
    }
    return stream;
  });
  const timeoutPromise = new Promise<never>((_, reject) => {
    timeoutHandle = window.setTimeout(() => {
      timedOut = true;
      reject(new Error(CAMERA_STREAM_TIMEOUT_MESSAGE));
    }, GET_USER_MEDIA_TIMEOUT_MS);
  });

  try {
    return await Promise.race([streamPromise, timeoutPromise]);
  } catch (error) {
    if (size && cameraErrorName(error) === 'OverconstrainedError') {
      throw new Error(i18n.t('errors.camera.size_unavailable', { width: size.width, height: size.height }), { cause: error });
    }
    const translated = translateCameraError(error);
    if (translated) {
      throw translated;
    }
    throw error;
  } finally {
    if (timeoutHandle !== undefined) {
      window.clearTimeout(timeoutHandle);
    }
  }
};

/**
 * A camera taller than widescreen usually loses the top and bottom of its
 * picture in the default size, and with them the front or back of the bed.
 * Switch it to its largest size. A camera that refuses keeps the default.
 */
const showWholePicture = async (stream: MediaStream) => {
  const track = stream.getVideoTracks()[0];
  const { width, height } = track?.getCapabilities?.() ?? {};
  if (!track || !width?.max || !height?.max || width.max / height.max > 1.7) return;
  const change = track.applyConstraints({
    width: { exact: width.max },
    height: { exact: height.max },
    resizeMode: { exact: 'none' },
  } as MediaTrackConstraints).catch((error: unknown) => {
    console.warn('The camera kept its default picture size', error);
  });
  let timeout: number | undefined;
  try {
    await Promise.race([
      change,
      new Promise<never>((_, reject) => {
        timeout = window.setTimeout(() => {
          stopStream(stream);
          reject(new Error(CAMERA_STREAM_TIMEOUT_MESSAGE));
        }, VIDEO_READY_TIMEOUT_MS);
      }),
    ]);
  } finally {
    window.clearTimeout(timeout);
  }
};

const createBrowserCameraSession = async (
  deviceId: string,
  size?: CameraCaptureSize,
  wholePicture = false,
  onStage?: (stage: BrowserCameraCaptureStage) => void,
  focusRun?: AbortSignal,
): Promise<BrowserCameraSession> => {
  onStage?.('opening');
  let stream: MediaStream;
  try {
    stream = await requestCameraStream(deviceId, size);
  } catch (error) {
    const cause = error instanceof Error ? error.cause : undefined;
    if (!size || size.native || cameraErrorName(cause) !== 'OverconstrainedError') {
      throw error;
    }
    stream = await requestCameraStream(deviceId);
  }
  if (wholePicture && !size) await showWholePicture(stream);
  const video = document.createElement('video');
  video.muted = true;
  video.playsInline = true;
  video.srcObject = stream;

  // The session isn't visible to disposeBrowserCameraSession until warmup
  // completes. Release its tracks immediately if Stop arrives in that gap.
  const stopOpening = () => {
    stopStream(stream);
    video.srcObject = null;
  };
  try {
    focusRun?.throwIfAborted();
    focusRun?.addEventListener('abort', stopOpening, { once: true });
    await startVideoPlayback(video);
    await waitForVideoReady(video);
    onStage?.('warming');
    await waitForWarmupFrames(video);
    focusRun?.throwIfAborted();
  } catch (error) {
    if (video.srcObject) stopOpening();
    throw error;
  } finally {
    focusRun?.removeEventListener('abort', stopOpening);
  }

  return { deviceId, size, wholePicture, stream, video, idleTimer: null, focusRun };
};

const acquireBrowserCameraSession = async (
  deviceId: string,
  size?: CameraCaptureSize,
  wholePicture = false,
  onStage?: (stage: BrowserCameraCaptureStage) => void,
  focusRun?: AbortSignal,
): Promise<BrowserCameraSession> => {
  if (activeSession?.deviceId === deviceId && activeSession.focusRun === focusRun
    && activeSession.wholePicture === wholePicture
    && activeSession.size?.width === size?.width
    && activeSession.size?.height === size?.height
    && activeSession.size?.native === size?.native
    && sessionIsLive(activeSession)) {
    const session = activeSession;
    clearSessionIdleTimer(session);
    onStage?.('warming');
    await waitForWarmupFrames(session.video, 1);
    return session;
  }

  disposeBrowserCameraSession();
  const session = await createBrowserCameraSession(deviceId, size, wholePicture, onStage, focusRun);
  // Stop may have released the run while getUserMedia or video startup was pending.
  if (focusRun?.aborted || activeSession) {
    stopStream(session.stream);
    session.video.srcObject = null;
    focusRun?.throwIfAborted();
    throw new Error(CAMERA_BUSY_MESSAGE);
  }
  activeSession = session;
  return session;
};

const isRecoverableCaptureError = (error: unknown) => {
  if (!(error instanceof Error)) return false;
  return error.message.includes('Timed out waiting for camera')
    || error.message.includes('Timed out starting the camera')
    || error.message.includes('Failed to load camera stream')
    || error.message.includes('already in use');
};

export const resolveBrowserVideoInput = async (
  device: CameraDeviceInfo,
  cameraDevices: CameraDeviceInfo[] = [device],
  signal?: AbortSignal,
): Promise<MediaDeviceInfo> => {
  signal?.throwIfAborted();
  let browserDevice = await findVideoInput(device, cameraDevices);
  // Input enumeration can finish after the user stopped live view. Never
  // start the default camera for a permission check on a cancelled request.
  signal?.throwIfAborted();
  if (browserDevice?.deviceId) {
    return browserDevice;
  }

  const permissionStream = await requestCameraStream();
  stopStream(permissionStream);
  signal?.throwIfAborted();

  browserDevice = await findVideoInput(device, cameraDevices);
  signal?.throwIfAborted();
  if (browserDevice?.deviceId) {
    return browserDevice;
  }

  const videoInputs = await listVideoInputs();
  signal?.throwIfAborted();
  const nativeDeviceCount = cameraDevices.filter(
    (candidate) => candidate.backend_kind === 'native',
  ).length;
  if (videoInputs.length === 1 && nativeDeviceCount <= 1 && videoInputs[0]?.deviceId) {
    return videoInputs[0];
  }

  throw new Error(
    `Could not match "${device.display_name}" to an available browser camera. Available cameras: ${describeVideoInputs(videoInputs) || 'none'}.`,
  );
};

/**
 * Open a camera for watching. `aspectRatio` asks for video shaped like the
 * pictures a saved correction was made for, so the correction fits it.
 */
/**
 * Open a camera for live view. With `size`, the camera is opened in that
 * sensor mode, the one stills for its correction are taken in, so live view
 * matches them in framing and exposure. A camera without that exact mode is
 * opened in a smaller mode of the same shape.
 */
export async function openBrowserCameraMonitor(
  device: CameraDeviceInfo, devices: CameraDeviceInfo[], owner: AbortController,
  size?: { width: number; height: number },
): Promise<MediaStream> {
  owner.signal.throwIfAborted();
  if (activeSession?.focusRun) throw new Error(CAMERA_BUSY_MESSAGE);
  disposeBrowserCameraSession();
  monitorOwner = owner;
  const input = await resolveBrowserVideoInput(device, devices, owner.signal);
  owner.signal.throwIfAborted();
  let stream: MediaStream;
  try {
    stream = await requestCameraStream(input.deviceId, size && { ...size, native: true });
  } catch (error) {
    const cause = error instanceof Error ? error.cause : undefined;
    if (!size || cameraErrorName(cause) !== 'OverconstrainedError') throw error;
    owner.signal.throwIfAborted();
    stream = await requestCameraStream(input.deviceId, undefined, size.width / size.height);
  }
  if (owner.signal.aborted) {
    stopStream(stream);
    owner.signal.throwIfAborted();
  }
  owner.signal.addEventListener('abort', () => stopStream(stream), { once: true });
  return stream;
}

export const captureBrowserCameraFrame = async (
  device: CameraDeviceInfo,
  cameraDevices: CameraDeviceInfo[] = [device],
  options: BrowserCameraCaptureOptions = {},
): Promise<BrowserCameraFrame> => {
  if (!navigator.mediaDevices?.getUserMedia) {
    throw new Error(i18n.t('errors.camera.unavailable'));
  }

  const { focusRun } = options;
  focusRun?.throwIfAborted();
  if (activeSession?.focusRun && activeSession.focusRun !== focusRun) throw new Error(CAMERA_BUSY_MESSAGE);
  options.onStage?.('resolving');
  monitorOwner?.abort();
  const browserDevice = await resolveBrowserVideoInput(device, cameraDevices, focusRun);
  let lastError: unknown = null;

  for (let attempt = 0; attempt < 2; attempt += 1) {
    focusRun?.throwIfAborted();
    if (activeSession?.focusRun && activeSession.focusRun !== focusRun) throw new Error(CAMERA_BUSY_MESSAGE);
    if (attempt > 0) {
      options.onStage?.('retrying');
      disposeBrowserCameraSession();
    }

    // A larger picture that would not start is not asked for twice.
    const wholePicture = Boolean(options.wholePicture) && attempt === 0;
    let session: BrowserCameraSession | null = null;
    try {
      session = await acquireBrowserCameraSession(
        browserDevice.deviceId, options.size, wholePicture, options.onStage, focusRun,
      );
      focusRun?.throwIfAborted();
      const video = session.video;
      const widthPx = video.videoWidth;
      const heightPx = video.videoHeight;
      if (widthPx <= 0 || heightPx <= 0) {
        throw new Error(i18n.t('errors.camera.empty_frame'));
      }

      if (options.size?.native && (widthPx !== options.size.width || heightPx !== options.size.height)) {
        throw new Error(i18n.t('errors.camera.size_unavailable', { width: options.size.width, height: options.size.height }));
      }

      if (options.settleFrames) {
        await waitForWarmupFrames(video, options.settleFrames);
      }

      options.onStage?.('capturing');
      const canvas = document.createElement('canvas');
      canvas.width = widthPx;
      canvas.height = heightPx;
      const ctx = canvas.getContext('2d');
      if (!ctx) {
        throw new Error(i18n.t('errors.camera.canvas_failed'));
      }
      ctx.drawImage(video, 0, 0, widthPx, heightPx);

      options.onStage?.('encoding');
      const imageData = await encodeCanvasPng(canvas);
      focusRun?.throwIfAborted();
      // withFocusCamera releases its own session in finally. Only standalone
      // stills need an idle timer. No frames are requested during a move.
      if (!focusRun) scheduleSessionDisposal(session);

      return {
        imageData,
        widthPx,
        heightPx,
        mediaType: 'image/png',
      };
    } catch (error) {
      lastError = error;
      if (session && activeSession === session) {
        disposeBrowserCameraSession();
      }
      if (attempt > 0 || !(wholePicture || isRecoverableCaptureError(error))) {
        throw error;
      }
    }
  }

  throw lastError;
};
