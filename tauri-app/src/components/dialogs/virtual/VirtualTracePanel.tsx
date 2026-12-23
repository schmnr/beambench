import { useEffect, useMemo, useReducer, useState, type Dispatch } from 'react';
import { labels, faultNames } from './labels';
import { Cable, Home, Pause, Play, RotateCcw, Scan, Square, TriangleAlert } from '../../../icons';
import { virtualMachineService, type VirtualTarget, type VirtualTrace } from '../../../services/virtualMachineService';
import {
  FAULTS, bounds, busy, fits, simulate, simulation, virtualControls,
  type Action, type Fault, type Simulation,
} from '../../../utils/virtualMachine';
import { DialogButton, DialogNotice } from '../../shared/DialogPrimitives';
import { NumberInput } from '../../shared/NumberInput';
import { RangeInput } from '../../shared/RangeInput';
import { Select } from '../../shared/Select';
import { Toggle } from '../../shared/Toggle';
import { TraceBed } from './TraceBed';

export function VirtualTracePanel({ target, fixture, active }: {
  target: VirtualTarget; fixture: string; active: boolean;
}) {
  const [trace, setTrace] = useState<VirtualTrace>();
  const [retry, setRetry] = useState(0);
  const [error, setError] = useState('');
  useEffect(() => {
    let current = true;
    setError('');
    virtualMachineService.trace(target.id, fixture).then((compiled) => {
      if (current) setTrace(compiled);
    }).catch((e) => { if (current) setError(String(e)); });
    return () => { current = false; };
  }, [target.id, fixture, retry]);
  if (error) return (
    <DialogNotice tone="error" role="alert" actions={
      <DialogButton onClick={() => setRetry(retry + 1)}>{labels.tryAgain}</DialogButton>
    }>{error}</DialogNotice>
  );
  if (!trace) return <p role="status">{labels.loading}</p>;
  const workspace = { ...target, width: trace.width ?? target.width, height: trace.height ?? target.height };
  return (
    <div className="space-y-2">
      {trace.warnings.map((warning, i) => <DialogNotice key={i} tone="warning">{warning}</DialogNotice>)}
      <div className="flex flex-wrap items-center gap-2 px-1 text-hint text-bb-text-muted">
        <code>{target.driver}</code> · {trace.fidelity} · {`Steps · ${trace.motions.length}`}
      </div>
      {trace.motions.length ? <Simulator target={workspace} trace={trace} active={active} />
        : <DialogNotice tone="warning">{labels.unavailable}</DialogNotice>}
    </div>
  );
}

const COMMIT = 'blur';
const actions = {
  home: { type: 'home' },
  origin: { type: 'origin' },
  clearOrigin: { type: 'clearOrigin' },
  arm: { type: 'arm' },
  pedal: { type: 'pedal' },
  reset: { type: 'reset' },
  resume: { type: 'resume' },
  pause: { type: 'pause' },
  start: { type: 'start' },
  frame: { type: 'frame' },
  cancel: { type: 'cancel' },
  stop: { type: 'stop' },
  disconnect: { type: 'disconnect' },
  connect: { type: 'connect' },
  jog: (axis: keyof Simulation['position'], delta: number) => ({ type: 'jog', axis, delta } as const),
  feed: (value: number) => ({ type: 'feed', value } as const),
  powerCap: (value: number) => ({ type: 'powerCap', value } as const),
  inject: (fault: Fault) => ({ type: 'inject', fault } as const),
  schedule: (at: Simulation['scheduled']) => ({ type: 'schedule', at } as const),
} as const;

type Controls = { state: Simulation; dispatch: Dispatch<Action> };

function MotionControls({ state, dispatch }: Controls) {
  const [step, setStep] = useState(1);
  const { target, origin } = state;
  const { jog, home, pedal } = virtualControls(target);
  const disabled = busy(state) || !state.connected || !!state.fault;
  const axes = (['x', 'y', 'z', 'a'] as const).filter((axis) =>
    axis === 'a' ? target.rotary : axis === 'z' ? target.z : jog);
  if (!axes.length && !pedal) return null;
  return (
    <div className="space-y-2 border-t border-bb-border pt-2">
      {axes.length > 0 && <>
        <NumberInput label={labels.stepMm} min={0.01} max={100} step={0.1}
          value={step} commit="blur" onChange={setStep} disabled={disabled} wrapLabel />
        <div className="flex flex-wrap gap-1" role="group" aria-label={labels.jog}>
          {axes.map((axis) => <div key={axis} className="inline-flex gap-0.5">
            {[-1, 1].map((sign) => {
              const action = actions.jog(axis, sign * step);
              return (
                <DialogButton key={sign} disabled={disabled || simulate(state, action) === state}
                  className="px-2" onClick={() => dispatch(action)}>
                  {axis.toUpperCase()}{sign < 0 ? '−' : '+'}{axis === 'a' && '°'}
                </DialogButton>
              );
            })}
          </div>)}
        </div>
        {(target.z || target.rotary) && <p className="text-hint text-bb-text-muted">{labels.axes}</p>}
      </>}
      {jog && <>
        <div className="flex flex-wrap gap-1">
          {home && <DialogButton disabled={disabled} icon={<Home size={14} />} onClick={() => dispatch(actions.home)}>
            {labels.home}
          </DialogButton>}
          <DialogButton disabled={disabled} onClick={() => dispatch(actions.origin)}>
            {labels.origin}
          </DialogButton>
          <DialogButton tone="quiet" disabled={disabled} onClick={() => dispatch(actions.clearOrigin)}>
            {labels.clearUserOrigin}
          </DialogButton>
        </div>
        <p className="text-hint text-bb-text-muted">
          {labels.userOrigin} · {origin.x.toFixed(2)}, {origin.y.toFixed(2)} {labels.unit}
        </p>
      </>}
      {pedal && <div className="flex flex-wrap items-center justify-between gap-2">
        <Toggle label={labels.armFootPedal} checked={state.armed}
          disabled={disabled} onChange={() => dispatch(actions.arm)} />
        <DialogButton disabled={disabled || !state.armed} onClick={() => dispatch(actions.pedal)}>
          {labels.pedal}
        </DialogButton>
      </div>}
    </div>
  );
}

function FaultControls({ state, dispatch }: Controls) {
  const [fault, setFault] = useState<Fault>('usb');
  const [step, setStep] = useState(() => Math.max(1, state.trace.findIndex((m) => m.power > 0) + 1));
  const blocked = !state.connected || !!state.fault;
  return (
    <section className="space-y-2 rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel">
      <h3 className="flex items-center gap-1.5 text-title"><TriangleAlert size={15} />{labels.faults}</h3>
      <Select label={labels.faults} hideLabel value={fault} selectClassName="min-w-0 flex-1"
        options={FAULTS.map((value) => ({ value, label: faultNames[value] }))}
        onChange={(value) => setFault(value as Fault)} />
      <NumberInput label={labels.at} value={step} onChange={(value) => setStep(Math.round(value))}
        min={1} max={state.trace.length} commit="blur" wrapLabel />
      <div className="flex flex-wrap gap-2">
        <DialogButton disabled={blocked || state.framing || (busy(state) && step <= state.index)}
          onClick={() => dispatch(actions.schedule({ fault, step }))}>{labels.schedule}</DialogButton>
        <DialogButton tone="danger" disabled={blocked} onClick={() => dispatch(actions.inject(fault))}>
          {labels.inject}
        </DialogButton>
      </div>
      {state.scheduled && <div role="status" className="flex flex-wrap items-center justify-between gap-1 text-bb-warning-fg">
        {faultNames[state.scheduled.fault]} · {state.scheduled.step}
        <DialogButton tone="quiet" onClick={() => dispatch(actions.schedule(null))}>{labels.cancel}</DialogButton>
      </div>}
    </section>
  );
}

function Simulator({ target, trace, active }: { target: VirtualTarget; trace: VirtualTrace; active: boolean }) {
  const [state, dispatch] = useReducer(simulate, undefined, () => simulation(target, trace.motions));
  const controls = virtualControls(target);
  const [rate, setRate] = useState(1);
  const box = useMemo(() => bounds(trace.motions), [trace]);
  const inside = fits(target, state.origin, box);
  const locked = !!state.fault || !state.connected;
  const ready = inside && !locked && !busy(state);
  const running = state.phase === 'running';
  const phase = state.fault ? faultNames[state.fault]
    : !state.connected ? labels.disconnected
    : state.phase === 'stopped' ? labels.stopped
    : state.phase[0].toUpperCase() + state.phase.slice(1);

  useEffect(() => {
    if (!active || !running) return;
    let last = performance.now();
    const timer = window.setInterval(() => {
      const now = performance.now();
      dispatch({ type: 'tick', value: (now - last) * rate });
      last = now;
    }, 40);
    return () => window.clearInterval(timer);
  }, [active, running, rate]);

  return (
    <div className="flex flex-wrap items-start gap-3">
      <section className="min-w-0 flex-[2_1_390px] space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span role="status" className={state.fault ? 'text-bb-error-fg' : 'text-bb-text'}>
            {state.framing && <>{labels.frame} · </>}{phase}
          </span>
          <span className="text-bb-text-muted tabular-nums">
            {`Elapsed · ${(state.elapsedMs / 1000).toFixed(2)} s`}
          </span>
          <DialogButton tone="quiet" icon={<RotateCcw size={14} />} onClick={() => dispatch(actions.reset)}>
            {labels.clear}
          </DialogButton>
        </div>
        {state.fault && <DialogNotice tone="error" role="alert">
          {state.unconfirmed ? labels.unconfirmed : labels.interlock}
        </DialogNotice>}
        {!inside && <DialogNotice tone="warning">{labels.outsideWorkspace}</DialogNotice>}
        <div className="flex flex-wrap items-center gap-2">
          {state.phase === 'paused' ? (
            <DialogButton tone="primary" icon={<Play size={15} />} onClick={() => dispatch(actions.resume)}>
              {labels.resume}
            </DialogButton>
          ) : running && !controls.aliencell ? (
            <DialogButton icon={<Pause size={15} />} onClick={() => dispatch(actions.pause)}>
              {labels.pause}
            </DialogButton>
          ) : (
            <DialogButton tone="primary" disabled={!ready} icon={<Play size={15} />} onClick={() => dispatch(actions.start)}>
              {labels.start}
            </DialogButton>
          )}
          {controls.frame && <DialogButton disabled={!ready} icon={<Scan size={15} />} onClick={() => dispatch(actions.frame)}>
            {labels.frame}
          </DialogButton>}
          {!controls.aliencell && <>
            <DialogButton disabled={!busy(state)} onClick={() => dispatch(actions.cancel)}>{labels.cancelJob}</DialogButton>
            <DialogButton disabled={locked} icon={<Square size={14} />} tone="danger" onClick={() => dispatch(actions.stop)}>
              {labels.stop}
            </DialogButton>
          </>}
          <Select label={labels.speed} value={String(rate)} onChange={(v) => setRate(Number(v))}
            options={[0.25, 1, 5, 25, 100].map((n) => ({ value: String(n), label: `${n}×` }))} />
        </div>
        <TraceBed state={state} />
      </section>
      {!controls.exportOnly && (
        <div className="min-w-0 flex-[1_1_310px] space-y-3">
          <section className="space-y-2 rounded-bb-panel bg-bb-panel p-3 shadow-bb-panel">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h3 className="text-title">{labels.controls}</h3>
              <DialogButton tone={state.connected ? 'secondary' : 'primary'} icon={<Cable size={15} />}
                disabled={!!state.fault || busy(state)} onClick={() => dispatch(state.connected ? actions.disconnect : actions.connect)}>
                {state.connected ? labels.disconnect : labels.connect}
              </DialogButton>
            </div>
            {controls.aliencell && <DialogNotice tone="warning">{labels.aliencell}</DialogNotice>}
            <RangeInput label={`${labels.feed} (%)`} min={10} max={200}
              value={state.feed} onChange={(value) => dispatch(actions.feed(value))} disabled={locked} numberCommit={COMMIT} />
            <RangeInput label={labels.cap} min={0} max={100}
              value={state.powerCap} onChange={(value) => dispatch(actions.powerCap(value))} disabled={locked} numberCommit={COMMIT} />
            <MotionControls state={state} dispatch={dispatch} />
          </section>
          <FaultControls state={state} dispatch={dispatch} />
        </div>
      )}
    </div>
  );
}
