import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { CameraDeviceInfo } from '../../types/camera';
import { openBrowserCameraMonitor } from '../../services/browserCameraCapture';
import { useCameraStore } from '../../stores/cameraStore';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { drawCameraWorkArea, drawCorrectedCameraImage } from '../../canvas/cameraOverlay';
import { fitsCameraWorkArea, useCameraWorkArea } from './cameraWorkArea';
import { useCameraToneFilter } from './CameraToneFilter';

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
    return () => player.getVideoPlaybackQuality().totalVideoFrames;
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

export function CameraLiveView({ device, devices }: { device: CameraDeviceInfo; devices: CameraDeviceInfo[] }) {
  const { t } = useTranslation();
  const tone = useCameraToneFilter();
  const video = useRef<HTMLVideoElement>(null);
  const corrected = useRef<HTMLCanvasElement>(null);
  const [showCorrected, setShowCorrected] = useState(false);
  // The correction the camera overlay uses for this camera, if it has one.
  const correction = useCameraStore((s) => {
    const overlay = s.overlayState;
    if (overlay?.selected_camera_id && overlay.selected_camera_id !== device.camera_id) return null;
    const saved = overlay?.alignment ?? s.alignment;
    return saved?.image_warp && saved.image_width_px && saved.image_height_px ? saved : null;
  });
  // Where the canvas places this camera's picture on the work area, if anywhere.
  const placement = useCameraWorkArea(device.camera_id);
  const owner = useRef<AbortController | null>(null);
  const [watching, setWatching] = useState(false);
  const [error, setError] = useState('');
  const [fps, setFps] = useState<number | null>(null);
  const remote = useRemoteHostStore(s => s.enabled);
  const busy = useCameraStore(s => s.loading || s.autofocusing);

  useEffect(() => () => owner.current?.abort(), [remote]);
  if (remote) return null;

  async function start() {
    if (busy || owner.current) return;
    const controller = new AbortController();
    const player = video.current;
    if (!player) return;
    owner.current = controller;
    let timer: ReturnType<typeof setInterval> | undefined;
    controller.signal.addEventListener('abort', () => {
      clearInterval(timer);
      player.srcObject = null;
      owner.current = null;
      setWatching(false);
      setShowCorrected(false);
      setFps(null);
    }, { once: true });
    setError('');
    setWatching(true);
    try {
      const warp = correction?.image_warp;
      const sourceWidth = correction?.image_width_px ?? 0;
      const sourceHeight = correction?.image_height_px ?? 0;
      // Open the camera in the mode its stills are taken in, so the picture
      // has the framing and exposure the canvas shows.
      const mode = placement
        ? { width: placement.sourceWidthPx, height: placement.sourceHeightPx }
        : warp ? { width: sourceWidth, height: sourceHeight } : undefined;
      const stream = await openBrowserCameraMonitor(device, devices, controller, mode);
      controller.signal.throwIfAborted();
      player.srcObject = stream;
      const disconnected = () => {
        controller.abort();
        setError(t('errors.camera.stream_failed'));
      };
      for (const track of stream.getVideoTracks()) {
        track.addEventListener('ended', disconnected, { once: true, signal: controller.signal });
      }
      await player.play();
      controller.signal.throwIfAborted();
      const canvas = corrected.current;
      // The correction fits only video shaped like the pictures it was made for.
      const sameShape = warp && player.videoWidth > 0 && player.videoHeight > 0 && Math.abs(
        player.videoWidth / player.videoHeight - sourceWidth / sourceHeight,
      ) < 0.01 * sourceWidth / sourceHeight;
      const onWorkArea = placement && fitsCameraWorkArea(placement, player.videoWidth, player.videoHeight);
      const context = onWorkArea || (warp && sameShape) ? canvas?.getContext('2d') : null;
      const frameVideo = player as HTMLVideoElement & {
        requestVideoFrameCallback?: (callback: () => void) => number;
      };
      const nextFrame = (draw: () => void) => {
        if (typeof frameVideo.requestVideoFrameCallback === 'function') {
          frameVideo.requestVideoFrameCallback(draw);
        } else {
          setTimeout(draw, 66);
        }
      };
      if (onWorkArea && placement && canvas && context) {
        // The same picture as the canvas: placed on the work area and cut to it.
        const pxPerMm = CORRECTED_VIEW_MAX_WIDTH_PX / placement.bedWidthMm;
        canvas.width = CORRECTED_VIEW_MAX_WIDTH_PX;
        canvas.height = Math.round(placement.bedHeightMm * pxPerMm);
        const draw = () => {
          if (controller.signal.aborted) return;
          context.setTransform(1, 0, 0, 1, 0, 0);
          context.clearRect(0, 0, canvas.width, canvas.height);
          drawCameraWorkArea(context, player, placement, pxPerMm, 24);
          nextFrame(draw);
        };
        draw();
        setShowCorrected(true);
      } else if (warp && canvas && context) {
        const scale = Math.min(1, CORRECTED_VIEW_MAX_WIDTH_PX / warp.output_width_px);
        canvas.width = Math.round(warp.output_width_px * scale);
        canvas.height = Math.round(warp.output_height_px * scale);
        const draw = () => {
          if (controller.signal.aborted) return;
          context.setTransform(scale, 0, 0, scale, 0, 0);
          context.clearRect(0, 0, warp.output_width_px, warp.output_height_px);
          drawCorrectedCameraImage(context, player, sourceWidth, sourceHeight, warp, 24);
          nextFrame(draw);
        };
        draw();
        setShowCorrected(true);
      }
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
  }

  return <div className="relative space-y-1">
    {tone.defs}
    <div className="flex items-center gap-2">
      <button type="button" className="rounded border border-bb-border px-2 py-1 hover:bg-bb-hover disabled:opacity-60"
        disabled={!watching && busy} onClick={() => watching ? owner.current?.abort() : void start()}>
        {t(watching ? 'panels.machine.camera.stop_live_view' : 'panels.machine.camera.start_live_view')}
      </button>
      {watching && <span className="text-bb-text-muted">
        {fps === null ? t('panels.machine.camera.capture_stage.opening') :
          fps === 0 ? t('panels.machine.camera.waiting_live_frames') : `${fps} fps`}
      </span>}
    </div>
    {/* Kept on the page while corrected, so the webview keeps playing it. */}
    <video ref={video} hidden={!watching} autoPlay muted playsInline style={tone.style}
      aria-label={showCorrected ? undefined : device.display_name} aria-hidden={showCorrected || undefined}
      className={showCorrected ? 'pointer-events-none absolute h-px w-px opacity-0'
        : 'max-h-64 w-full rounded bg-bb-bg object-contain'} />
    <canvas ref={corrected} hidden={!showCorrected} role="img" style={tone.style}
      aria-label={showCorrected ? device.display_name : undefined}
      className="max-h-64 w-full rounded bg-bb-bg object-contain" />
    {error && <p role="alert">{error}</p>}
  </div>;
}
