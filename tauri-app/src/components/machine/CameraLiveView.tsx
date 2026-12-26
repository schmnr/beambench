import { cameraControl } from '../../commands/workspaceControls';
import { type ReactNode, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { CameraDeviceInfo } from '../../types/camera';
import { openBrowserCameraMonitor } from '../../services/browserCameraCapture';
import { selectAlignmentPreview, useCameraStore } from '../../stores/cameraStore';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { drawCameraWorkArea, drawCorrectedCameraImage } from '../../canvas/cameraOverlay';
import { fitsCameraWorkArea, useCameraWorkArea } from './cameraWorkArea';
import { useCameraToneFilter } from './CameraToneFilter';
import { Square, VideoCamera } from '../../icons';
import { ToolButton } from '../shared/ToolButton';

/** Widest corrected picture drawn per frame. The panel shows it smaller. */
const CORRECTED_VIEW_MAX_WIDTH_PX = 1280;

/**
 * How many frames the video has shown so far. Where the webview reports each
 * frame as it is presented, those are counted: on macOS the playback quality
 * never counts the frames of a camera stream.
 */
function frameCounter(player: HTMLVideoElement, signal: AbortSignal): () => number {
  const frameVideo = player as HTMLVideoElement & {
    requestVideoFrameCallback?: (callback: () => void) => number;
  };
  if (typeof frameVideo.requestVideoFrameCallback !== 'function') {
    return () => player.getVideoPlaybackQuality?.().totalVideoFrames ?? 0;
  }
  let frames = 0;
  const count = () => {
    if (signal.aborted) return;
    frames += 1;
    frameVideo.requestVideoFrameCallback?.(count);
  };
  frameVideo.requestVideoFrameCallback(count);
  return () => frames;
}

export interface CameraLiveViewState {
  watching: boolean;
  error: string;
  button: ReactNode;
  preview: ReactNode;
}

/**
 * Controls a native browser camera live stream and separates its toolbar
 * toggle from its preview frame so callers can swap the latest capture slot
 * in place when live view is active.
 */
export function useCameraLiveView(
  device: CameraDeviceInfo | null,
  devices: CameraDeviceInfo[],
  resetKey = '',
): CameraLiveViewState {
  const { t } = useTranslation();
  const tone = useCameraToneFilter();
  const video = useRef<HTMLVideoElement>(null);
  const corrected = useRef<HTMLCanvasElement>(null);
  const [showCorrected, setShowCorrected] = useState(false);
  const cameraId = device?.camera_id ?? null;
  // The correction the camera overlay uses for this camera, if it has one.
  const correction = useCameraStore((s) => {
    if (!cameraId) return null;
    const overlay = s.overlayState;
    if (overlay?.selected_camera_id && overlay.selected_camera_id !== cameraId) return null;
    const saved = selectAlignmentPreview(s) ?? overlay?.alignment ?? s.alignment;
    return saved?.image_warp && saved.image_width_px && saved.image_height_px ? saved : null;
  });
  // Where the canvas places this camera's picture on the work area, if anywhere.
  const placement = useCameraWorkArea(cameraId ?? undefined);
  const owner = useRef<AbortController | null>(null);
  const [watchKey, setWatchKey] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [fps, setFps] = useState<number | null>(null);
  const remote = useRemoteHostStore(s => s.enabled);
  const busy = useCameraStore(s => s.loading || !!s.focusRun);
  const [playing, setPlaying] = useState(false);

  const sessionKey = remote || !device ? '' : `${resetKey}:${device.camera_id}`;
  // A profile or camera change must end this request during render. A reset
  // in a passive effect alone still lets the next effect open the new device.
  const watching = watchKey === sessionKey;
  const latest = useRef({ device, devices, correction, placement, t });
  latest.current = { device, devices, correction, placement, t };

  // Reset live view and any stale error when the selected camera, profile, or remote mode changes.
  useEffect(() => {
    owner.current?.abort();
    setWatchKey(null);
    setError('');
  }, [sessionKey]);

  // Open and own the camera stream while watching is active; the video element
  // is mounted in the preview slot as soon as watching becomes true.
  useEffect(() => {
    if (!watching || !sessionKey) return;
    const { device: currentDevice, devices: currentDevices, correction: currentCorrection, placement: currentPlacement } = latest.current;
    const player = video.current;
    if (!currentDevice || !player) return;
    const controller = new AbortController();
    owner.current = controller;
    let timer: ReturnType<typeof setInterval> | undefined;
    controller.signal.addEventListener('abort', () => {
      clearInterval(timer);
      player.srcObject = null;
      if (owner.current === controller) owner.current = null;
      setWatchKey(null);
      setPlaying(false);
      setShowCorrected(false);
      setFps(null);
    }, { once: true });

    void (async () => {
      try {
        const warp = currentCorrection?.image_warp;
        const sourceWidth = currentCorrection?.image_width_px ?? 0;
        const sourceHeight = currentCorrection?.image_height_px ?? 0;
        // Open the camera in the mode its stills are taken in, so the picture
        // has the framing and exposure the canvas shows.
        const mode = currentPlacement
          ? { width: currentPlacement.sourceWidthPx, height: currentPlacement.sourceHeightPx }
          : warp ? { width: sourceWidth, height: sourceHeight } : undefined;
        const stream = await openBrowserCameraMonitor(currentDevice, currentDevices, controller, mode);
        controller.signal.throwIfAborted();
        player.srcObject = stream;
        const disconnected = () => {
          controller.abort();
          setError(latest.current.t('errors.camera.stream_failed'));
        };
        for (const track of stream.getVideoTracks()) {
          track.addEventListener('ended', disconnected, { once: true, signal: controller.signal });
        }
        await player.play();
        controller.signal.throwIfAborted();
        setPlaying(true);
        const shown = frameCounter(player, controller.signal);
        let previousFrames = shown();
        let previousTime = performance.now();
        timer = setInterval(() => {
          const frames = shown();
          const now = performance.now();
          setFps(Math.round(1000 * (frames - previousFrames) / (now - previousTime)));
          previousFrames = frames;
          previousTime = now;
        }, 2000);
      } catch (cause) {
        if (!controller.signal.aborted) {
          controller.abort();
          setError(cause instanceof Error ? cause.message : String(cause));
        }
      }
    })();

    return () => {
      controller.abort();
    };
  }, [watching, sessionKey]);

  // A new alignment can be previewed and dismissed while video keeps
  // playing. Replace just the drawing loop, leaving the camera open.
  useEffect(() => {
    const player = video.current;
    const canvas = corrected.current;
    const signal = owner.current?.signal;
    if (!playing || !player || !canvas || !signal) return;
    const warp = correction?.image_warp;
    const sourceWidth = correction?.image_width_px ?? 0;
    const sourceHeight = correction?.image_height_px ?? 0;
    const sameShape = warp && player.videoWidth > 0 && player.videoHeight > 0 && Math.abs(
      player.videoWidth / player.videoHeight - sourceWidth / sourceHeight,
    ) < 0.01 * sourceWidth / sourceHeight;
    const area = placement && fitsCameraWorkArea(placement, player.videoWidth, player.videoHeight) ? placement : null;
    const context = area || sameShape ? canvas.getContext('2d') : null;
    if (!context || (!area && !warp)) {
      setShowCorrected(false);
      return;
    }
    const width = area ? area.bedWidthMm : warp!.output_width_px;
    const height = area ? area.bedHeightMm : warp!.output_height_px;
    const scale = area ? CORRECTED_VIEW_MAX_WIDTH_PX / width : Math.min(1, CORRECTED_VIEW_MAX_WIDTH_PX / width);
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    let cancelled = false;
    const draw = () => {
      if (cancelled || signal.aborted) return;
      context.setTransform(1, 0, 0, 1, 0, 0);
      context.clearRect(0, 0, canvas.width, canvas.height);
      if (area) {
        drawCameraWorkArea(context, player, area, scale, 24);
      } else if (warp) {
        context.setTransform(scale, 0, 0, scale, 0, 0);
        drawCorrectedCameraImage(context, player, sourceWidth, sourceHeight, warp, 24);
      }
      if (typeof player.requestVideoFrameCallback === 'function') player.requestVideoFrameCallback(draw);
      else setTimeout(draw, 66);
    };
    draw();
    setShowCorrected(true);
    return () => { cancelled = true; };
  }, [playing, placement, correction]);

  const toggle = () => {
    if (watching) {
      owner.current?.abort();
      setWatchKey(null);
    } else if (!busy && !owner.current) {
      setError('');
      setWatchKey(sessionKey);
    }
  };

  useEffect(() => cameraControl.register(request => {
    if (request && (!sessionKey || (busy && !watching))) throw new Error('Camera unavailable or busy.');
    if (request != null && request !== watching) toggle();
    return { cameraId, watching, playing, fps, error };
  }));

  if (!device || remote) {
    return { watching: false, error: '', button: null, preview: null };
  }

  const button = (
    <ToolButton
      label={t(watching ? 'panels.machine.camera.stop_live_view' : 'panels.machine.camera.start_live_view')}
      icon={watching ? <Square size={16} aria-hidden /> : <VideoCamera size={16} aria-hidden />}
      tone={watching ? 'tint' : undefined}
      disabled={!watching && busy}
      onClick={toggle}
    />
  );

  const preview = watching ? (
    <div className="space-y-1">
      <div className="text-hint tabular-nums text-bb-text-muted">
        {fps === null ? t('panels.machine.camera.capture_stage.opening') :
          fps === 0 ? t('panels.machine.camera.waiting_live_frames') : `${fps} fps`}
      </div>
      <div className="relative h-32 overflow-hidden rounded-bb-control bg-bb-track shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))]">
        {tone.defs}
        {/* Kept on the page while corrected, so the webview keeps playing it. */}
        <video ref={video} autoPlay muted playsInline style={tone.style}
          aria-label={showCorrected ? undefined : device.display_name} aria-hidden={showCorrected || undefined}
          className={showCorrected ? 'pointer-events-none absolute h-px w-px opacity-0'
            : 'h-full w-full object-contain'} />
        <canvas ref={corrected} hidden={!showCorrected} role="img" style={tone.style}
          aria-label={showCorrected ? device.display_name : undefined}
          className="h-full w-full object-contain" />
      </div>
    </div>
  ) : null;

  return { watching, error, button, preview };
}

export function CameraLiveView({ device, devices }: { device: CameraDeviceInfo; devices: CameraDeviceInfo[] }) {
  const live = useCameraLiveView(device, devices);
  if (!live.button) return null;
  return <>
    {live.button}
    {(live.preview || live.error) && (
      <div className="relative order-last min-w-0 basis-full space-y-1">
        {live.preview}
        {live.error && <p role="alert">{live.error}</p>}
      </div>
    )}
  </>;
}
