import { create } from 'zustand';
import type { JobProgress, MachineRuntimeState } from '../types/machine';
import type { ConsoleEntry } from '../types/console';
import type { FeedbackReportInput } from '../types/feedback';
import { invoke } from './invoke';

type Runtime = Pick<
  MachineRuntimeState,
  | 'controller_driver'
  | 'controller_family'
  | 'controller_model'
  | 'transport_kind'
  | 'product_tier'
  | 'evidence_state'
  | 'experimental_mode'
>;
type Identity = { key: string; driver: Runtime; preset: string | null; revision: number | null };
export type Result =
  | 'completed'
  | 'failed'
  | 'cancelled'
  | 'disconnected'
  | 'interrupted'
  | 'startFailed'
  | 'tickFailed';
export type Observation = 'unobserved' | 'matched' | 'different' | 'noOutput';
export const checks = ['position','size','output','controls','accessories'] as const;
export type PhysicalChecks = Partial<Record<typeof checks[number], 'matched'|'different'|'unobserved'>>;
export function assessFirstUse(r: Report, observed:Observation, physical:PhysicalChecks){
  const concerns = r.outcome!=='completed'||!!r.anomalies.length||observed==='different'||observed==='noOutput'||
    checks.some(k=>physical[k]==='different')||!!(r.latest && r.latest.sent!==r.latest.acknowledged);
  const status=concerns?'needsReview':observed==='matched'?'ownerMatch':'inconclusive';
  return {status,physical,verified:false};
}
type Snapshot = {
  state: string;
  ms: number;
  sent: number;
  acknowledged: number;
  total: number;
  retries: number;
  elapsed: number;
};
type Report = Identity & {
  start: number;
  outcome: Result;
  duration: number;
  transitions: Snapshot[];
  latest?: Snapshot;
  anomalies: string[];
  errorClass?: string;
  source?: string;
  lastState?: string;
  lastSession?: string;
  machineEvents?: { ms: number; session: string; run: string }[];
  consoleSummary?: Omit<Traffic, 'sample' | 'delaysMs'> & {
    minMs?: number;
    maxMs?: number;
    adjacentTimings: number;
  };
};
type Wire = ConsoleEntry & { channel?: string; size?: number };
type Label = { channel?: string; size?: number; ms: number; direction: string; text: string };
type Journal = { entries: Wire[]; runState?: string; sessionState?: string };
type Traffic = {
  sample: Label[];
  sent: number;
  received: number;
  errors: number;
  ok: number;
  checked: number;
  mismatches: number;
  delaysMs: number[];
};
type State = {
  armed?: Identity;
  series?: { id: Identity; left: number };
  current?: Report;
  review?: Report;
  traffic?: Traffic;
  reading?: boolean;
  revision: number;
};
const pending = 'bb.firstUse.pending.v1';
const done = 'bb.firstUse.done.v1.';
const link = 'bb.firstUse.discovery.v1';
function read(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function write(key: string, value?: string) {
  try {
    if (value === undefined) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
    window.dispatchEvent(new Event('beambench:editor-choices'));
  } catch {
    /* In-memory only. */
  }
}
export function rememberDiscovery(id: string) {
  if (/^[a-zA-Z0-9_-]{1,100}$/.test(id)) write(link, id);
}
export const lastDiscovery = () => read(link);
export function recover(): Report | undefined {
  try {
    const data = JSON.parse(read(pending) ?? 'null');
    if (
      data?.key &&
      data.driver &&
      Array.isArray(data.transitions) &&
      Array.isArray(data.anomalies)
    )
      return data;
  } catch {
    /* Ignore an invalid local draft. */
  }
}
export const useFirstUse = create<State>(() => ({ review: recover(), revision: 0 }));
const state = useFirstUse.getState;
const set = useFirstUse.setState;
export function identity(
  profile: string,
  r: Runtime,
  preset?: string | null,
  revision?: number | null,
): Identity {
  const {
    controller_driver,
    controller_family,
    controller_model,
    transport_kind,
    product_tier,
    evidence_state,
    experimental_mode,
  } = r;
  const driver = {
    controller_driver,
    controller_family,
    controller_model,
    transport_kind,
    product_tier,
    evidence_state,
    experimental_mode,
  };
  return {
    key: JSON.stringify([profile, driver, revision]),
    driver,
    preset: preset ?? null,
    revision: revision ?? null,
  };
}
export function alreadyOffered(id: Identity) {
  return !!read(done + id.key);
}
export function decline(id: Identity) {
  write(done + id.key, 'declined');
  set({ series: undefined, armed: undefined, revision: state().revision + 1 });
}
export function arm(id?: Identity, repeat = false) {
  if (!id) set({ armed: undefined, series: undefined });
  else if (!state().review && !state().current)
    set({ armed: id, series: repeat && id.driver.product_tier === 'experimental' ? { id, left: 3 } : undefined });
}
export function discard(receipt = 'discarded') {
  const r = state().review;
  if (!r) return;
  write(done + r.key, receipt);
  write(pending);
  const batch=state().series;
  const next=receipt==='submitted'&&batch&&batch.id.key===r.key&&batch.left>1
    ? {id:batch.id,left:batch.left-1} : undefined;
  set({ armed:next?.id, series:next, review: undefined, traffic: undefined, reading: false, revision: state().revision + 1 });
}
export function captureArgs(): [] | [number] {
  const r = state().current;
  return r ? [r.start] : [];
}
export function begin(profile: string | null, preview: boolean) {
  const a = state().armed;
  if (!a || preview || !profile || JSON.parse(a.key)[0] !== profile) return;
  const current: Report = {
    ...a,
    start: Date.now(),
    outcome: 'interrupted',
    duration: 0,
    transitions: [],
    anomalies: [],
  };
  set({ armed: undefined, current });
  write(pending, JSON.stringify(current));
}
function flag(r: Report, tag: string) {
  if (!r.anomalies.includes(tag)) r.anomalies.push(tag);
}
function classify(error: string) {
  if (/timeout|timed out/i.test(error)) return 'timeout';
  if (/disconnect|broken pipe|connection lost/i.test(error)) return 'connection';
  if (/alarm/i.test(error)) return 'alarm';
  if (/acknowledg|protocol|response/i.test(error)) return 'response';
  return 'other';
}
export function machineEvent(session: string, run: string) {
  const r = state().current;
  if (!r) return;
  const events = (r.machineEvents ??= []);
  const last = events[events.length - 1];
  if (last?.session === session && last.run === run) return;
  if (events.length < 24) events.push({ ms: Math.max(0, Date.now() - r.start), session, run });
  else flag(r, 'machineTimelineLimited');
  if (['alarm', 'error'].includes(session) || ['alarm', 'door'].includes(run))
    flag(r, 'unexpectedState');
  write(pending, JSON.stringify(r));
}
export function progress(p: JobProgress) {
  const r = state().current;
  if (!r) return;
  const last = r.latest;
  const next = {
    state: p.state,
    ms: Math.max(0, Date.now() - r.start),
    sent: p.sent_lines,
    acknowledged: p.acknowledged_lines,
    total: p.total_lines,
    retries: p.resent_line_batches ?? 0,
    elapsed: p.elapsed_secs,
  };
  r.latest = next;
  r.duration = next.ms;
  r.source = p.planned_laser_source ?? r.source;
  if (next.retries) flag(r, 'retransmission');
  if (p.error_message) r.errorClass = classify(p.error_message);
  if (next.acknowledged > next.sent) flag(r, 'acknowledgementsExceedSent');
  if (last && (last.sent > next.sent || last.acknowledged > next.acknowledged))
    flag(r, 'counterReset');
  if (next.state === 'completed' && next.sent > next.acknowledged) flag(r, 'completionWithAckGap');
  if (next.state !== last?.state) {
    if (r.transitions.length < 20) r.transitions.push(next);
    else flag(r, 'timelineLimited');
    write(pending, JSON.stringify(r));
  }
  if (p.state === 'failed' || p.state === 'completed' || p.state === 'cancelled') finish(p.state);
}
export function traffic(entries: Wire[], start: number, end: number): Traffic {
  const t: Traffic = {
    sample: [],
    sent: 0,
    received: 0,
    errors: 0,
    ok: 0,
    checked: 0,
    mismatches: 0,
    delaysMs: [],
  };
  let prev: number | undefined;
  let request: Wire | undefined;
  for (const row of entries) {
    const stamp = Date.parse(row.timestamp);
    if (!(stamp >= start && stamp <= end)) continue;
    const ms = stamp - start;
    if (row.direction === 'sent') {
      t.sent++;
      prev = ms;
      request = row;
    } else {
      t.received++;
      if (/^ok\b/i.test(row.content.trim())) t.ok++;
      if (/^(error|alarm|fail)\b/i.test(row.content.trim())) t.errors++;
      if (prev !== undefined && ms >= prev) t.delaysMs.push(ms - prev);
      if (
        request?.channel &&
        request.channel === row.channel &&
        request.content.startsWith('feff') &&
        request.content.length >= 16
      ) {
        const list = row.channel === 'list';
        const expected = list ? 'fa01' : request.content.slice(12, 16);
        // Only check the list sequence tag and routine control replies that echo a tag.
        if (list || expected.startsWith('aa')) {
          t.checked++;
          if (
            !row.content.startsWith('feff') ||
            row.content.slice(12, 16) !== expected ||
            (list && row.content.slice(8, 10) !== request.content.slice(8, 10))
          )
            t.mismatches++;
        }
      }
      request = undefined;
      prev = undefined;
    }
    t.sample.push({
      ms,
      size: row.size,
      channel: row.channel,
      direction: row.direction,
      text: row.content.slice(0, 112),
    });
  }
  t.sample = t.sample.slice(-12);
  return t;
}
export function finish(outcome: Result, error?: string) {
  const r = state().current;
  if (!r) return;
  const end = Date.now();
  r.duration = Math.max(0, end - r.start);
  r.outcome = outcome;
  if (error) r.errorClass = classify(error);
  if (outcome !== 'completed') flag(r, outcome);
  write(pending, JSON.stringify(r));
  set({ current: undefined, review: r, reading: true });
  void Promise.resolve()
    .then(() => invoke<Journal | null>('first_use_console', { startMs: r.start, endMs: end }))
    .then((log) => {
      if (!log || state().review !== r) return;
      const stats = traffic(log.entries, r.start, end);
      if (stats.sample.length) {
        const { sample, delaysMs, ...counts } = stats;
        void sample;
        r.consoleSummary = {
          ...counts,
          adjacentTimings: delaysMs.length,
          minMs: delaysMs.length ? Math.min(...delaysMs) : undefined,
          maxMs: delaysMs.length ? Math.max(...delaysMs) : undefined,
        };
      }
      r.lastState = log.runState;
      r.lastSession = log.sessionState;
      if (stats.errors) flag(r, 'controllerError');
      if (stats.mismatches) flag(r, 'responseTagMismatch');
      if (
        ['alarm', 'door'].includes(log.runState ?? '') ||
        ['error', 'alarm'].includes(log.sessionState ?? '')
      )
        flag(r, 'unexpectedState');
      write(pending, JSON.stringify(r));
      set({ traffic: stats });
    })
    .catch(() => undefined)
    .finally(() => {
      if (state().review === r) set({ reading: false });
    });
}
export function connectionChanged() {
  arm();
  finish('disconnected');
}
export function reportInput(
  r: Report,
  t: Traffic | undefined,
  observed: Observation,
  notes: string,
  raw: boolean,
  discovery: string,
  physical: PhysicalChecks = {},
): FeedbackReportInput {
  const { key, start, consoleSummary, ...summary } = r;
  void key;
  void start;
  const delays = t?.delaysMs ?? [];
  const evidence = {
    schema: 'first-use-v1',
    assessment: assessFirstUse(r,observed,physical),
    ...summary,
    observed,
    discovery: discovery.trim() || undefined,
    expectations: {
      terminal: 'completed',
      sent: r.latest?.sent,
      acknowledged: r.latest?.acknowledged,
      gap: r.latest ? r.latest.sent - r.latest.acknowledged : undefined,
    },
    console:
      t && t.sample.length
        ? {
            coverage: 'job-tail-only',
            sent: t.sent,
            received: t.received,
            errors: t.errors,
            ok: t.ok,
            checkedTags: t.checked,
            tagMismatches: t.mismatches,
            adjacentTimings: delays.length,
            minMs: delays.length ? Math.min(...delays) : undefined,
            maxMs: delays.length ? Math.max(...delays) : undefined,
            sample: raw ? t.sample : undefined,
          }
        : consoleSummary
          ? { coverage: 'saved-summary', ...consoleSummary }
          : { coverage: 'unavailable' },
    maturity: {
      discoveryLinked: !!discovery.trim(),
      driverAvailable: true,
      acknowledgementsObserved: (r.latest?.acknowledged ?? 0) > 0,
      ownerReportsMatch: assessFirstUse(r,observed,physical).status === 'ownerMatch',
      productionApproved: r.driver.product_tier === 'supported',
    },
  };
  return {
    kind: 'connectivity',
    title:
      'First use · ' +
      (r.driver.controller_driver ?? r.driver.controller_model ?? 'controller') +
      ' · ' +
      r.outcome,
    notes: notes.trim() || 'Owner observation · ' + observed,
    description: JSON.stringify(evidence),
    source_context: { source: 'driver_validation', feature: 'first_use' },
    include_project_file: false,
  };
}
