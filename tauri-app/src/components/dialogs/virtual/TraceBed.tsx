import { memo, useEffect, useId, useMemo, useState } from 'react';
import { labels } from './labels';
import { StepBack, StepForward, ZoomIn, ZoomOut } from '../../../icons';
import type { Motion } from '../../../services/virtualMachineService';
import { frameBounds, power, type Simulation } from '../../../utils/virtualMachine';
import { DialogButton } from '../../shared/DialogPrimitives';
import { IconButton } from '../../shared/IconButton';
import { rangeTrackBackground } from '../../shared/RangeInput';

const AXES = ['x', 'y', 'z', 'a'] as const;

const PathLayer = memo(function PathLayer({ motions }: { motions: readonly Motion[] }) {
  // Keep the full geometry static during playback, including large raster traces.
  // Start a new subpath across laser transitions so travel is never shown as cut.
  const paths = useMemo(() => {
    const segments = Array.from({ length: 11 }, (): string[] => []);
    let x = 0, y = 0, previous = -1;
    for (const motion of motions) {
      const group = Math.min(10, Math.ceil(motion.power / 10));
      if (group !== previous || (motion.x === x && motion.y === y)) segments[group].push(`M${x} ${y}`);
      segments[group].push(`L${motion.x} ${motion.y}`);
      x = motion.x;
      y = motion.y;
      previous = group;
    }
    return segments.map((list) => list.join(''));
  }, [motions]);
  return (
    <g fill="none" strokeLinecap="round">
      <path data-testid="virtual-travel" d={paths[0]} stroke="currentColor" className="text-bb-text-dim" strokeDasharray="3 5"
        strokeWidth={1} vectorEffect="non-scaling-stroke" />
      {paths.map((path, level) => level > 0 && path && <path key={level} data-testid="virtual-mark"
        d={path} stroke="currentColor" className="text-bb-accent" opacity={0.3 + level * 0.07}
        strokeWidth={1.8} vectorEffect="non-scaling-stroke" />)}
    </g>
  );
});

export function TraceBed({ state }: { state: Simulation }) {
  const id = useId();
  const [zoom, setZoom] = useState(false);
  const [inspection, setInspection] = useState<number>();
  const { target: { width, height }, position, trace, route, index, origin } = state;
  useEffect(() => {
    setInspection(undefined);
  }, [state.phase]);
  const box = useMemo(() => frameBounds(trace), [trace]);
  const flipX = state.target.origin === 'top_right';
  const flipY = state.target.origin === 'bottom_left';
  const viewWidth = zoom ? Math.max(1, box.x1 - box.x0) : width;
  const viewHeight = zoom ? Math.max(1, box.y1 - box.y0) : height;
  const viewX = zoom ? (flipX ? width - origin.x - box.x1 : origin.x + box.x0) : 0;
  const viewY = zoom ? (flipY ? height - origin.y - box.y1 : origin.y + box.y0) : 0;
  const edge = Math.max(viewWidth, viewHeight);
  const spacing = Math.pow(10, Math.floor(Math.log10(edge / 8)));
  const marker = edge / 100;
  const margin = marker * (zoom ? 12 : 3);
  const isFrame = state.framing;
  const inspecting = state.phase !== 'running' && inspection !== undefined && inspection < route.length;
  const selected = inspecting ? inspection : Math.min(index, route.length - 1);
  const motion = route[selected];
  const before = route[selected - 1];
  const dx = isFrame ? 0 : origin.x;
  const dy = isFrame ? 0 : origin.y;
  const laser = power(state);
  const slider = labels.trace;
  return (
    <div className="min-w-0 rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel">
      <div className="mb-2 flex flex-wrap items-center justify-between gap-2 text-bb-text-muted">
        <span className="font-mono tabular-nums">{width} × {height} {labels.unit}</span>
        <DialogButton tone="quiet" icon={zoom ? <ZoomOut size={14} /> : <ZoomIn size={14} />}
          onClick={() => setZoom(!zoom)}>
          {zoom ? labels.fitToBed : labels.zoomToFit}
        </DialogButton>
        <span className="flex items-center gap-1 text-hint">
          <span className="mr-1 w-6 border-t-2 border-bb-accent" />{labels.output}
          <span className="ml-2 mr-1 w-6 border-t border-dashed border-bb-text-muted" />{labels.travel}
        </span>
      </div>
      <svg role="img" aria-label={slider} viewBox={`${viewX - margin} ${viewY - margin} ${viewWidth + margin * 2} ${viewHeight + margin * 2}`}
        className="h-[clamp(195px,28vh,340px)] w-full rounded-bb-control bg-bb-input">
        <defs>
          <pattern id={id} width={spacing} height={spacing} patternUnits="userSpaceOnUse">
            <path d={`M${spacing} 0H0V${spacing}`} fill="none" className="text-bb-border" stroke="currentColor"
              vectorEffect="non-scaling-stroke" />
          </pattern>
        </defs>
        <g data-testid="virtual-axes" transform={`translate(${flipX ? width : 0} ${flipY ? height : 0}) scale(${flipX ? -1 : 1} ${flipY ? -1 : 1})`}>
          <rect width={width} height={height} fill={`url(#${id})`} className="text-bb-text-dim" stroke="currentColor"
            vectorEffect="non-scaling-stroke" />
          <g transform={`translate(${origin.x} ${origin.y})`}>
            <PathLayer motions={trace} />
            {state.framing && <rect x={box.x0} y={box.y0} width={box.x1 - box.x0} height={box.y1 - box.y0}
              className="text-bb-warning-fg" fill="none" stroke="currentColor" strokeWidth={2} vectorEffect="non-scaling-stroke" />}
          </g>
          {motion && <line x1={(before?.x ?? (isFrame ? position.x : 0)) + dx} y1={(before?.y ?? (isFrame ? position.y : 0)) + dy} x2={motion.x + dx} y2={motion.y + dy}
            className="text-bb-warning" stroke="currentColor" strokeWidth={3} strokeLinecap="round" vectorEffect="non-scaling-stroke" />}
          <g transform={`translate(${position.x} ${position.y})`} data-testid="virtual-head"
            className={laser === null ? 'text-bb-error-fg' : laser > 0 ? 'text-bb-warning-fg' : 'text-bb-text'}>
            <circle r={marker} fill="none" stroke="currentColor" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
            <path d={`M${-2 * marker} 0h${4 * marker}M0 ${-2 * marker}v${4 * marker}`} stroke="currentColor" vectorEffect="non-scaling-stroke" />
          </g>
        </g>
      </svg>
      <div className="my-2 flex flex-wrap justify-between gap-2 font-mono tabular-nums" data-testid="virtual-position">
        {AXES.map((axis) => (
          <span key={axis}>{axis.toUpperCase()} {position[axis].toFixed(2)}{axis === 'a' ? '°' : ''}</span>
        ))}
        <span>{labels.power} {laser === null ? '?' : `${laser.toFixed(1)}%`}</span>
      </div>
      <div className="flex items-center gap-1">
        <IconButton icon={<StepBack size={15} />} label={labels.back}
          disabled={state.phase === 'running' || selected === 0} onClick={() => setInspection(selected - 1)} />
        <input className="bb-range min-w-0 flex-1" aria-label={slider} type="range"
          value={selected + 1} min={1} max={route.length} disabled={state.phase === 'running' || route.length <= 1}
          style={{ background: rangeTrackBackground(selected, 0, Math.max(1, route.length - 1)) }}
          onChange={(event) => setInspection(Number(event.target.value) - 1)} />
        <IconButton icon={<StepForward size={15} />} label={labels.next}
          disabled={state.phase === 'running' || selected === route.length - 1} onClick={() => setInspection(selected + 1)} />
        <span className="font-mono text-hint">{selected + 1} / {route.length}</span>
      </div>
      {motion && <div className="mt-1 rounded-bb-control bg-bb-input px-2 py-2 font-mono text-label">
        <code className="block max-h-20 select-text overflow-auto [overflow-wrap:anywhere]">{motion.command}</code>
        <div className="mt-1 text-hint text-bb-text-muted">
          {[`X ${(motion.x + dx).toFixed(2)}`, `Y ${(motion.y + dy).toFixed(2)}`,
            `Z ${motion.z.toFixed(2)}`, `A ${motion.a.toFixed(2)}°`, `${motion.power.toFixed(1)}%`, `${motion.ms.toFixed(1)} ms`].join(' · ')}
        </div>
      </div>}
    </div>
  );
}
