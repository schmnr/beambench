import { correlate } from './laserEvidenceCorrelation';
import { polling } from './laserEvidenceDiscovery';
import { studies } from './laserEvidenceTrials';
import type { OnboardingDossierInput, OnboardingTriageResult } from '../types/onboarding';
import type { Action, Evidence, Transport } from './laserEvidence';
import type { Frame } from './laserEvidenceFrames';

export type Settings = {
  kind: 'factory' | 'settings';
  fields: Record<string, unknown>;
  unresolved: string[];
  warnings?: number;
};
export const features = ['jobFormat', 'coordinates', 'controls', 'faults', 'interlock', 'focus', 'camera', 'rotary', 'sources', 'frame', 'work_light'] as const;
export type Feature = typeof features[number];
export type Outcome = 'documented' | 'missing' | 'unavailable' | 'matches' | 'different';
export type Supplement = { feature: Feature; format: 'export' | 'log'; frames: Frame[] };
export type CandidateResult = { baseline: 'matching' | 'changed' | 'differentDevice' | 'inconclusive'; matched: number; compared: number };

const signature = (f: Frame) => [f.direction, f.endpoint, f.channel, f.protocol, f.hex].join('/');
const statusRequest = 'feff00148000aa05' + '00'.repeat(11) + 'af';
const statusReply = (f: Frame) => f.direction === 'in' && f.hex.length === 80 && f.hex.startsWith('feff00288001aa05')
  && f.hex.endsWith('af') && ['00', '01'].includes(f.hex.slice(36,38));

function familyHint(frame: Frame) {
  if (frame.direction !== 'in') return;
  let line = '';
  for (let i = 0; i < Math.min(512, frame.hex.length); i += 2) line += String.fromCharCode(parseInt(frame.hex.slice(i,i+2),16));
  if (/\bfluidnc\b/i.test(line)) return 'FluidNC';
  if (/\bgrblhal\b/i.test(line)) return 'grblHAL';
  if (/\bgrbl\s+\d+\.\d+/i.test(line)) return 'GRBL';
  if (/firmware_name:\s*marlin\b/i.test(line)) return 'Marlin';
  if (/\bsmoothieware\b/i.test(line)) return 'Smoothieware';
}

export function traceStats(frames: Frame[], unknown = false) {
  const patterns = new Map<string, number>();
  const pairs = new Map<string, { sentIndex: number; replyIndex: number; count: number; minUs: number; maxUs: number }>();
  const candidates = new Set<string>();
  let requests = 0, replies = 0, statusPairs = 0, incoming = 0;
  const endpoints = new Set<number>();
  const counts: number[] = [];
  let last = -1;
  for (const [i, f] of frames.entries()) {
    const key = signature(f);
    if (!patterns.has(key)) patterns.set(key, i);
    const first = patterns.get(key)!;
    counts[first] = (counts[first] ?? 0) + 1;
    if (f.endpoint !== undefined) endpoints.add(f.endpoint);
    const family = unknown ? undefined : familyHint(f);
    if (family) candidates.add(family);
    if (f.direction === 'out') {
      if (!unknown && f.hex === statusRequest) requests++;
      last = i;
    } else {
      incoming++;
      if (!unknown && statusReply(f)) replies++;
      // Adjacency only. No packet reassembly or causal claims.
      if (last !== i - 1 || last < 0 || frames[last].stream !== f.stream || frames[last].protocol !== f.protocol) continue;
      const sent = frames[last];
      const delta = f.us - sent.us;
      if (!unknown && sent.hex === statusRequest && statusReply(f)) statusPairs++;
      const sentIndex = patterns.get(signature(sent))!;
      const id = [sentIndex, first].join('/');
      const pair = pairs.get(id) ?? { sentIndex, replyIndex: first, count: 0, minUs: delta, maxUs: delta };
      pair.count++;
      pair.minUs = Math.min(pair.minUs, delta);
      pair.maxUs = Math.max(pair.maxUs, delta);
      pairs.set(id, pair);
    }
  }
  if (statusPairs >= 2) candidates.add('BSL');
  return {
    count: frames.length, incoming, outgoing: frames.length - incoming, distinct: patterns.size,
    endpoints: [...endpoints], candidates: [...candidates], statusRequests: requests, statusReplies: replies, statusPairs,
    repeated: [...patterns.values()].filter((i) => counts[i] > 1).map((i) => ({ frameIndex: i, count: counts[i] }))
      .sort((a,b) => b.count - a.count).slice(0,16),
    adjacentPairTypes: pairs.size, adjacentPairs: [...pairs.values()].sort((a,b) => b.count - a.count).slice(0,32),
  };
}

export function plan(e: Evidence, d: OnboardingDossierInput, triage: OnboardingTriageResult | null, transport: Transport,
  actions: Action[] = ['connect','idle']) {
  const traces = actions.flatMap((action) => {
    const frames = e[action]?.trace.frames;
    return frames?.length ? [{ action, offlineCheck: e.unknown ? undefined : e[action]?.trace.offlineCheck, ...traceStats(frames,e.unknown), repeatedTailPairs: polling(frames) }] : [];
  });
  const settings = e.configuration ?? [];
  const has = (k: string) => settings.some((s) => s.fields[k] != null);
  const fields = [...new Set(settings.flatMap((s) => Object.keys(s.fields).filter((k) => s.fields[k] != null)))];
  const hints = new Set(traces.flatMap((s) => s.candidates));
  const detected = e.unknown ? undefined : triage?.matched_adapter;
  const protocols = e.unknown ? [] : settings.flatMap((s) => typeof s.fields.protocol === 'string' ? [s.fields.protocol] : []);
  const ask: string[] = [];
  const connect = traces.find((s) => s.action === 'connect');
  if (transport === 'file') {
    if (!connect) ask.push('sample');
  } else {
    if (!connect) ask.push('connection');
    else if (!connect.incoming || !connect.outgoing) ask.push('both');
    else if (connect.distinct <= 2 && connect.count >= 6) ask.push('repeat');
    if (!traces.some((s) => s.action === 'idle') && !(e.unknown && connect && connect.repeatedTailPairs >= 8 && connect.distinct > 2)) ask.push('idle');
  }
  if (settings.some((s) => s.unresolved.length > 0 || s.warnings)) ask.push('verifySettings');
  if (!settings.length) ask.push('config');
  if (!e.firmware && !has('firmwareVersion')) ask.push('firmware');
  if (!e.software && !has('softwareVersion')) ask.push('software');
  if (!d.workspace_mm && !has('travelMm') && !(has('widthMm') && has('heightMm'))) ask.push('dimensions');
  if (!d.manual_url?.trim()) ask.push('manual');
  const comparisons = studies(e.trials, actions.flatMap((a) => e[a]?.trace.frames ?? []));
  const related: Partial<Record<Feature, string[]>> = {
    jobFormat: ['width', 'position'], coordinates: ['position'], controls: ['waitStop', 'pause'],
    faults: ['recovery'], focus: ['focus'], sources: ['source'], rotary: ['accessory'],
  };
  const relevant = features.filter((k) => {
    if (k === 'camera') return d.peripherals?.camera || has('camera') || has('cameraMatrices');
    if (k === 'focus') return d.peripherals?.autofocus || has('focus') || has('pointTables');
    if (k === 'rotary') return d.peripherals?.rotary || has('rotaryDiameterMm');
    if (k === 'sources') return d.motion_kind === 'galvo' || has('sourceProfiles');
    if (k === 'frame') return d.motion_kind === 'galvo' || Boolean(e.followupFeatures?.includes('frame')) || has('frame');
    if (k === 'work_light') return Boolean(e.followupFeatures?.includes('work_light')) || Boolean(e.outcomes?.work_light) || Boolean(e.supplements?.some((s) => s.feature === 'work_light')) || has('work_light');
    return true;
  });
  const featureReview = relevant.map((feature) => {
    const evidence = comparisons.some((r) => r.complete && related[feature]?.includes(r.task)) || e.supplements?.some((v) => v.feature === feature) ||
      (feature === 'jobFormat' && transport === 'file' && !!connect) ||
      (feature === 'coordinates' && has('calibration')) || (feature === 'sources' && has('sourceProfiles')) ||
      (feature === 'interlock' && has('coverSetting')) || has(feature);
    const owner = e.outcomes?.[feature];
    if (!evidence && !owner) ask.push(feature);
    return { feature, evidence, owner, verified: false };
  });
  if (e.validation && !e.build?.trim()) ask.push('build');
  const recorded = new Set<string>();
  for (const action of actions) for (const f of e[action]?.trace.frames ?? []) recorded.add(signature(f));
  // Manufacturer logs often omit USB endpoint numbers. Compare direction and bytes only here.
  const payloadKey = (f: Frame) => f.direction + '/' + f.hex;
  const payloads = new Set(actions.flatMap((a) => (e[a]?.trace.frames ?? []).map(payloadKey)));
  const additional = (e.supplements ?? []).map((s) => ({
    feature: s.feature, format: s.format, ...traceStats(s.frames,e.unknown),
    newPatterns: new Set(s.frames.map(payloadKey).filter((key) => !payloads.has(key))).size,
  }));
  return {
    genericDiscovery: e.unknown || undefined, families: [...hints], configured: protocols, matchedAdapter: detected ?? undefined,
    timeline: actions.includes('connect') && e.connect?.trace.markers
      ? correlate(e.connect.trace,actions.includes('idle') ? e.idle?.trace.frames : undefined) : undefined,
    evidenceOnly: true, verifiedSupport: false, distinctTransfers: recorded.size, traces, additional, comparisons,
    unresolved: [...new Set(settings.flatMap((s) => s.unresolved))], settingsFields: fields, featureReview, next: ask,
    needsHardwareReview: featureReview.map((f) => f.feature),
    validation: { owner: e.validation, build: e.build, comparison: e.baseline },
  };
}

// A comparison file is never trusted as a driver or copied into the new report.
export function compareBundle(text: string, e: Evidence, transport: Transport, triage: OnboardingTriageResult | null,
  model: string): CandidateResult {
  const old = JSON.parse(text);
  if (old?.schema !== 'beam-bench-transfers-v1' || !Array.isArray(old.recordings) || !model.trim()
    || typeof old.model !== 'string') throw new Error('bundle');
  const device = triage?.diff.usb_devices.length === 1 ? triage.diff.usb_devices[0] : null;
  if (old.transport !== transport || old.model.trim().toLowerCase() !== model.trim().toLowerCase()
    || (old.usb && (old.usb.vendor !== device?.vendor_id || old.usb.product !== device?.product_id))) {
    return { baseline: 'differentDevice', matched: 0, compared: 0 };
  }
  let compared = 0, matched = 0;
  for (const key of ['connect','idle'] as const) {
    const current = e[key];
    const prev = old.recordings.find((r: { action: string }) => r?.action === (transport === 'file' ? 'export' : key));
    if (!current?.trace.frames?.length || !Array.isArray(prev?.frames) || prev.source !== current.source) continue;
    if (prev.frames.length > 8192) throw new Error('size');
    const ref = new Set<string>();
    for (const f of prev.frames) {
      if (!f || !['in','out'].includes(f.direction) || typeof f.hex !== 'string' || !f.hex.length || f.hex.length % 2
        || /[^0-9a-f]/i.test(f.hex)) throw new Error('frame');
      ref.add(signature(f));
    }
    const active = new Set(current.trace.frames.map(signature));
    compared += new Set([...ref, ...active]).size;
    for (const sig of active) if (ref.has(sig)) matched++;
  }
  return { baseline: !compared ? 'inconclusive' : compared === matched ? 'matching' : 'changed', matched, compared };
}
