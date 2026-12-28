import i18n from '../i18n';
import { isLinuxPlatform } from '../utils/platform';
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

// Give WebKitGTK a turn to detach its decoder before GStreamer stops
// capture. A new request waits for that device release, including retries.
let releasing: Promise<void> | undefined;

const releaseVideo = (video: HTMLVideoElement, stream: MediaStream, remove = false) => {
  if (video.srcObject === stream) {
    video.pause();
    video.srcObject = null;
    if (remove) video.remove();
  }
  if (!isLinuxPlatform()) {
    stopStream(stream);
    return;
  }
  const pending = new Promise<void>((resolve) => {
    window.setTimeout(() => {
      stopStream(stream);
      if (releasing === pending) releasing = undefined;
      resolve();
    }, 50);
  });
  releasing = pending;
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
  releaseVideo(session.video, session.stream, true);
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

const waitForVideoReady = (video: HTMLVideoElement, signal?: AbortSignal) => new Promise<void>((resolve, reject) => {
  signal?.throwIfAborted();
  let settled = false;
  const cancel = () => {
    settled = true;
    cleanup();
    reject(signal?.reason);
  };

  const cleanup = () => {
    window.clearTimeout(timeout);
    signal?.removeEventListener('abort', cancel);
    video.removeEventListener('loadedmetadata', finish);
    video.removeEventListener('canplay', finish);
    video.removeEventListener('resize', finish);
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

  if (video.readyState >= HTMLMediaElement.HAVE_METADATA && video.videoWidth > 0 && video.videoHeight > 0) {
    finish();
    return;
  }

  signal?.addEventListener('abort', cancel, { once: true });
  video.addEventListener('loadedmetadata', finish);
  video.addEventListener('canplay', finish);
  video.addEventListener('resize', finish);
  video.addEventListener('error', fail);
});

// Browser media promises may outlive the view or focus operation that
// requested them. Cancel our wait even if the camera driver never replies.
const waitForCamera = async <T>(
  pending: Promise<T>, signal: AbortSignal | undefined, timeoutMs: number, message: string,
): Promise<T> => {
  let timeout: number | undefined;
  let cancel: (() => void) | undefined;
  try {
    return await Promise.race([
      pending,
      new Promise<never>((_, reject) => {
        signal?.throwIfAborted();
        cancel = () => reject(signal?.reason);
        signal?.addEventListener('abort', cancel, { once: true });
        timeout = window.setTimeout(() => reject(new Error(message)), timeoutMs);
      }),
    ]);
  } finally {
    if (cancel) signal?.removeEventListener('abort', cancel);
    if (timeout !== undefined) window.clearTimeout(timeout);
  }
};

const startVideoPlayback = async (video: HTMLVideoElement, signal?: AbortSignal) => {
  signal?.throwIfAborted();
  await waitForCamera(video.play(), signal, VIDEO_READY_TIMEOUT_MS, i18n.t('errors.camera.preview_timeout'));
};

const waitForWarmupFrames = async (
  video: HTMLVideoElement, frameCount = WARMUP_FRAME_COUNT, signal?: AbortSignal,
) => {
  signal?.throwIfAborted();
  const frameVideo = video as HTMLVideoElement & {
    requestVideoFrameCallback?: (callback: () => void) => number;
  };
  // A hidden webview can decode without presenting a frame. Only use the
  // timed fallback if pixels are actually available after the warmup.
  const hidden = document.hidden;
  if (hidden || typeof frameVideo.requestVideoFrameCallback !== 'function') {
    await new Promise<void>((resolve, reject) => {
      const cancel = () => {
        window.clearTimeout(timeout);
        reject(signal?.reason);
      };
      const timeout = window.setTimeout(() => {
        signal?.removeEventListener('abort', cancel);
        resolve();
      }, FALLBACK_WARMUP_MS);
      signal?.addEventListener('abort', cancel, { once: true });
    });
    signal?.throwIfAborted();
    if (hidden && (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA || !video.videoWidth || !video.videoHeight)) {
      throw new Error(i18n.t('errors.camera.warmup_timeout'));
    }
    return;
  }

  for (let frame = 0; frame < frameCount; frame += 1) {
    signal?.throwIfAborted();
    await new Promise<void>((resolve, reject) => {
      let id: number | undefined;
      const cleanup = () => {
        window.clearTimeout(timeout);
        signal?.removeEventListener('abort', cancel);
        if (id !== undefined) video.cancelVideoFrameCallback?.(id);
      };
      const cancel = () => {
        cleanup();
        reject(signal?.reason);
      };
      const timeout = window.setTimeout(() => {
        cleanup();
        reject(new Error(i18n.t('errors.camera.warmup_timeout')));
      }, VIDEO_READY_TIMEOUT_MS);
      signal?.addEventListener('abort', cancel, { once: true });
      id = frameVideo.requestVideoFrameCallback?.(() => {
        id = undefined;
        cleanup();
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

// An ID may be retried only if its label identified exactly one device
// both before and after the failure. A sibling can disappear in between.
const uniqueInputs = new WeakSet<MediaDeviceInfo>();
const listVideoInputs = async (signal?: AbortSignal): Promise<MediaDeviceInfo[]> => {
  signal?.throwIfAborted();
  const devices = await waitForCamera(
    navigator.mediaDevices.enumerateDevices(), signal, GET_USER_MEDIA_TIMEOUT_MS, CAMERA_STREAM_TIMEOUT_MESSAGE,
  );
  const inputs = devices.filter((candidate) => candidate.kind === 'videoinput');
  for (const input of inputs) {
    if (input.label.trim() && inputs.filter((other) => other.label === input.label).length === 1) {
      uniqueInputs.add(input);
    } else {
      uniqueInputs.delete(input);
    }
  }
  return inputs;
};

export const findVideoInput = async (
  device: CameraDeviceInfo,
  cameraDevices: CameraDeviceInfo[] = [device],
  signal?: AbortSignal,
): Promise<MediaDeviceInfo | null> => {
  const videoInputs = await listVideoInputs(signal);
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
  input?: MediaDeviceInfo, size?: CameraCaptureSize, aspectRatio = 16 / 9,
  signal?: AbortSignal, retryId = true,
): Promise<MediaStream> => {
  while (releasing) await releasing;
  signal?.throwIfAborted();
  const browserDeviceId = input?.deviceId;
  const streamPromise = navigator.mediaDevices.getUserMedia({
    audio: false,
    video: {
      ...(isLinuxPlatform() && { frameRate: { ideal: 30 } }),
      ...(browserDeviceId && { deviceId: { exact: browserDeviceId } }),
      width: size ? { exact: size.width } : { ideal: 1280 },
      height: size ? { exact: size.height } : { ideal: Math.round(1280 / aspectRatio) },
      ...(size?.native && { resizeMode: { exact: 'none' } }),
    },
  });

  try {
    return await waitForCamera(streamPromise, signal, GET_USER_MEDIA_TIMEOUT_MS, CAMERA_STREAM_TIMEOUT_MESSAGE);
  } catch (error) {
    // getUserMedia itself cannot be cancelled. Stop a late stream, even
    // when the camera permission prompt outlives the cancelled operation.
    void streamPromise.then(stopStream, () => {});
    signal?.throwIfAborted();
    // WebKit can rotate opaque IDs between enumeration and opening. Never
    // retry on a default camera or choose between identical USB labels.
    if (isLinuxPlatform() && retryId && input && uniqueInputs.has(input)
      && ['NotFoundError', 'OverconstrainedError'].includes(cameraErrorName(error) ?? '')) {
      signal?.throwIfAborted();
      const available = await listVideoInputs(signal);
      const matches = available.filter((item) => item.label === input.label);
      if (matches.length === 1 && matches[0].deviceId && !available.some((item) => item.deviceId === browserDeviceId)) {
        return requestCameraStream(matches[0], size, aspectRatio, signal, false);
      }
    }
    if (size && cameraErrorName(error) === 'OverconstrainedError') {
      throw new Error(i18n.t('errors.camera.size_unavailable', { width: size.width, height: size.height }), { cause: error });
    }
    const translated = translateCameraError(error);
    if (translated) {
      throw translated;
    }
    throw error;
  }
};

/**
 * A camera taller than widescreen usually loses the top and bottom of its
 * picture in the default size, and with them the front or back of the bed.
 * Switch it to its largest size. A camera that refuses keeps the default.
 */
const showWholePicture = async (stream: MediaStream, signal?: AbortSignal) => {
  signal?.throwIfAborted();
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
  await waitForCamera(change, signal, VIDEO_READY_TIMEOUT_MS, CAMERA_STREAM_TIMEOUT_MESSAGE);
};

const createBrowserCameraSession = async (
  input: MediaDeviceInfo,
  size?: CameraCaptureSize,
  wholePicture = false,
  onStage?: (stage: BrowserCameraCaptureStage) => void,
  focusRun?: AbortSignal,
): Promise<BrowserCameraSession> => {
  const { deviceId } = input;
  onStage?.('opening');
  let stream: MediaStream;
  try {
    stream = await requestCameraStream(input, size, undefined, focusRun);
  } catch (error) {
    const cause = error instanceof Error ? error.cause : undefined;
    if (!size || size.native || cameraErrorName(cause) !== 'OverconstrainedError') {
      throw error;
    }
    stream = await requestCameraStream(input, undefined, undefined, focusRun);
  }
  if (wholePicture && !size) {
    try {
      await showWholePicture(stream, focusRun);
    } catch (error) {
      stopStream(stream);
      throw error;
    }
  }
  const video = document.createElement('video');
  video.muted = true;
  video.playsInline = true;
  if (isLinuxPlatform()) {
    // Detached videos can stop receiving frames under WebKitGTK.
    video.setAttribute('aria-hidden', 'true');
    video.style.cssText = 'position:fixed;left:-2px;top:0;width:1px;height:1px;pointer-events:none';
    document.body.append(video);
  }
  video.srcObject = stream;

  // The session isn't visible to disposeBrowserCameraSession until warmup
  // completes. Release its tracks immediately if Stop arrives in that gap.
  const stopOpening = () => {
    if (video.srcObject === stream) releaseVideo(video, stream, true);
  };
  try {
    focusRun?.throwIfAborted();
    focusRun?.addEventListener('abort', stopOpening, { once: true });
    await startVideoPlayback(video, focusRun);
    await waitForVideoReady(video, focusRun);
    onStage?.('warming');
    await waitForWarmupFrames(video, WARMUP_FRAME_COUNT, focusRun);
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
  input: MediaDeviceInfo,
  size?: CameraCaptureSize,
  wholePicture = false,
  onStage?: (stage: BrowserCameraCaptureStage) => void,
  focusRun?: AbortSignal,
): Promise<BrowserCameraSession> => {
  if (activeSession?.deviceId === input.deviceId && activeSession.focusRun === focusRun
    && activeSession.wholePicture === wholePicture
    && activeSession.size?.width === size?.width
    && activeSession.size?.height === size?.height
    && activeSession.size?.native === size?.native
    && sessionIsLive(activeSession)) {
    const session = activeSession;
    clearSessionIdleTimer(session);
    onStage?.('warming');
    await waitForWarmupFrames(session.video, 1, focusRun);
    return session;
  }

  disposeBrowserCameraSession();
  const session = await createBrowserCameraSession(input, size, wholePicture, onStage, focusRun);
  // Stop may have released the run while getUserMedia or video startup was pending.
  if (focusRun?.aborted || activeSession) {
    releaseVideo(session.video, session.stream, true);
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
  let browserDevice = await findVideoInput(device, cameraDevices, signal);
  // Input enumeration can finish after the user stopped live view. Never
  // start the default camera for a permission check on a cancelled request.
  signal?.throwIfAborted();
  if (browserDevice?.deviceId) {
    return browserDevice;
  }

  const permissionStream = await requestCameraStream(undefined, undefined, undefined, signal);
  stopStream(permissionStream);
  signal?.throwIfAborted();

  browserDevice = await findVideoInput(device, cameraDevices, signal);
  signal?.throwIfAborted();
  if (browserDevice?.deviceId) {
    return browserDevice;
  }

  const videoInputs = await listVideoInputs(signal);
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
 * Open a camera for live view. With `size`, the camera is opened in that
 * sensor mode, the one stills for its correction are taken in, so live view
 * matches them in framing and exposure. A camera without that exact mode is
 * opened in a smaller mode of the same shape.
 */
export async function openBrowserCameraMonitor(
  device: CameraDeviceInfo, devices: CameraDeviceInfo[], owner: AbortController,
  size?: { width: number; height: number },
  player?: HTMLVideoElement,
): Promise<MediaStream> {
  owner.signal.throwIfAborted();
  if (activeSession?.focusRun) throw new Error(CAMERA_BUSY_MESSAGE);
  disposeBrowserCameraSession();
  monitorOwner = owner;
  const input = await resolveBrowserVideoInput(device, devices, owner.signal);
  owner.signal.throwIfAborted();
  const { signal } = owner;
  const start = async (exact: boolean) => {
    const stream = await requestCameraStream(
      input, exact && size ? { ...size, native: true } : undefined,
      size ? size.width / size.height : undefined, signal,
    );
    if (signal.aborted) {
      stopStream(stream);
      signal.throwIfAborted();
    }
    const release = () => player ? releaseVideo(player, stream) : stopStream(stream);
    signal.addEventListener('abort', release, { once: true });
    if (!player) return stream;
    try {
      player.srcObject = stream;
      await startVideoPlayback(player, signal);
      signal.throwIfAborted();
      await waitForVideoReady(player, signal);
      signal.throwIfAborted();
      if (stream.getTracks().some((track) => track.readyState === 'ended')) {
        throw new Error(i18n.t('errors.camera.stream_failed'));
      }
      return stream;
    } catch (error) {
      if (signal.aborted) throw error;
      signal.removeEventListener('abort', release);
      release();
      throw new Error(i18n.t('errors.camera.stream_failed'), { cause: error });
    }
  };
  try {
    return await start(!!size);
  } catch (error) {
    signal.throwIfAborted();
    const cause = error instanceof Error ? error.cause : undefined;
    const timedOut = isLinuxPlatform() && error instanceof Error && error.message === CAMERA_STREAM_TIMEOUT_MESSAGE;
    if (!size || (!cause && !timedOut)) throw error;
    return start(false);
  }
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
        browserDevice, options.size, wholePicture, options.onStage, focusRun,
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
        await waitForWarmupFrames(video, options.settleFrames, focusRun);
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
