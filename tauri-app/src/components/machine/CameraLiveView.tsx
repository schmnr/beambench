import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { CameraDeviceInfo } from '../../types/camera';
import { openBrowserCameraMonitor } from '../../services/browserCameraCapture';
import { useCameraStore } from '../../stores/cameraStore';
import { useRemoteHostStore } from '../../stores/remoteHostStore';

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
  const video = useRef<HTMLVideoElement>(null);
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
      setFps(null);
    }, { once: true });
    setError('');
    setWatching(true);
    try {
      const stream = await openBrowserCameraMonitor(device, devices, controller);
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

  return <div className="space-y-1">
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
    <video ref={video} hidden={!watching} autoPlay muted playsInline
      aria-label={device.display_name} className="max-h-64 w-full rounded bg-bb-bg object-contain" />
    {error && <p role="alert">{error}</p>}
  </div>;
}
