import { discovery } from './laserEvidenceDashboard';
import { cleanSetting } from './laserEvidenceSweep';
import { emissionStudy } from './laserEvidenceEmission';
import { stateStudy } from './laserEvidenceState';
import { offlineStudy, scanPrivacy } from './laserEvidenceOffline';
import { coverage, compareSettings, linkedProject } from './laserEvidenceGuide';
import { inspectSession, projectSummary, sessionIndex } from './laserEvidenceSessions';
import { eventNames, type Marker } from './laserEvidenceCorrelation';
import { privateSettings } from './laserEvidenceDiscovery';
import { plan } from './laserEvidenceAnalysis';
import type { OnboardingDossierInput, OnboardingTriageResult } from '../types/onboarding';
import { detected, type Action, type Evidence, type Trace } from './laserEvidence';

export type Frame = {
  direction: 'in' | 'out'; us: number; hex: string; endpoint?: number;
  protocol?: 'TCP' | 'UDP'; seq?: number | null; stream?: number; channel?: string;
};
export const maxBytes = 2 * 1024 * 1024;

export function fromFrames(frames: Frame[]): Trace {
  if (!frames.length || frames.length > 8192) throw new Error('frames');
  let bytes = 0, inbound = 0, elapsed = 0;
  for (const f of frames) {
    if (!Number.isSafeInteger(f.us) || f.us < elapsed || !['in','out'].includes(f.direction)
      || typeof f.hex !== 'string' || !f.hex.length || f.hex.length % 2 || /[^0-9a-f]/i.test(f.hex)) throw new Error('invalid');
    bytes += f.hex.length / 2;
    if (bytes > maxBytes) throw new Error('size');
    if (f.direction === 'in') inbound++;
    elapsed = f.us;
  }
  const samples = frames.slice(0, 16).map((f) => ({
    ms: Math.floor(f.us / 1000), length: f.hex.length / 2,
    endpoint: (f.direction === 'in' ? 128 : 0) + (f.protocol === 'UDP' ? 1 : 0),
  }));
  return { count: frames.length, bytes, inbound, elapsed: Math.floor(elapsed / 1000), samples, frames };
}

// Accept only complete timestamped hexadecimal records. Never retain arbitrary log lines.
export function hexLog(content: string): Trace {
  if (content.length > maxBytes) throw new Error('size');
  const rows = content.trim().split(/\r?\n/);
  if (/^ms,direction,hex(,channel)?$/i.test(rows[0])) rows.shift();
  if (rows.length > 8192) throw new Error('size');
  let start: number | undefined;
  if (rows[0]?.startsWith('{')) {
    const markers: Marker[] = [];
    const trace = fromFrames(rows.map((line) => {
      const r = JSON.parse(line);
      const time = Math.round(r.time_ms * 1000);
      if (typeof r.time_ms !== 'number' || r.time_ms < 0 || !Number.isSafeInteger(time) || typeof r.hex !== 'string'
        || (r.length !== undefined && r.length !== r.hex.length / 2)) throw new Error('format');
      const endpoint = typeof r.endpoint === 'string' && /^0x[0-9a-f]{1,2}$/i.test(r.endpoint) ? Number(r.endpoint) : r.endpoint;
      if (endpoint !== undefined && (!Number.isInteger(endpoint) || endpoint < 0 || endpoint > 255
        || Boolean(endpoint & 128) !== (r.direction === 'in'))) throw new Error('endpoint');
      start ??= time;
      if (eventNames.has(r.action)) markers.push({ label:r.action, ...(r.action==='parameters'&&cleanSetting(r.setting)?{setting:cleanSetting(r.setting)}:{}), us:time-start, precisionUs:1000 });
      return { us: time - start, direction: r.direction, hex: r.hex.toLowerCase(), endpoint };
    }));
    if (markers.length) {
      trace.markers = markers.slice(0,512);
      trace.markersLimited = markers.length > 512;
    }
    return trace;
  }
  return fromFrames(rows.map((row) => {
    const match = /^(\d{1,13})(?:,|\s+)(TX|RX|in|out)(?:,|:?\s+)([0-9a-f ]+)(?:,([0-9a-f-]{1,36}))?$/i.exec(row.trim());
    if (!match) throw new Error('format');
    const time = Number(match[1]);
    start ??= time;
    return { us: (time - start) * 1000, direction: /^(rx|in)$/i.test(match[2]) ? 'in' : 'out',
      hex: match[3].replace(/ /g, '').toLowerCase(), channel: match[4] };
  }));
}

// Import only payload-bearing bulk transfers from one USBPcap device.
// Never copy host identifiers, unrelated packet headers or arbitrary log fields.
export function usbFile(buffer: ArrayBuffer): Trace {
  const v = new DataView(buffer);
  const u32 = (i: number) => v.getUint32(i, true);
  if (buffer.byteLength > maxBytes || buffer.byteLength < 24 || u32(0) !== 0xa1b2c3d4 || u32(20) !== 249) throw new Error('format');
  const frames: Frame[] = [];
  let device: number | undefined;
  let start: number | undefined;
  for (let i = 24; i < buffer.byteLength;) {
    const h = i + 16;
    const n = u32(i + 8);
    const end = h + n;
    if (n < 27 || end > buffer.byteLength || n !== u32(i + 12) || u32(i + 4) >= 1000000) throw new Error('packet');
    const header = v.getUint16(h, true);
    if (header < 27 || header > n) throw new Error('header');
    device ??= u32(h + 17);
    if (device !== u32(h + 17)) throw new Error('device');
    if (v.getUint8(h + 22) === 3 && n > header) {
      if (frames.length >= 8192 || n - header !== u32(h + 23) || u32(h + 10) !== 0) throw new Error('transfer');
      const endpoint = v.getUint8(h + 21);
      const time = u32(i) * 1000000 + u32(i + 4);
      start ??= time;
      frames.push({ us: time - start, direction: endpoint & 128 ? 'in' : 'out', endpoint,
        hex: encodeHex(buffer.slice(h + header,end)) });
    }
    i = end;
  }
  return fromFrames(frames);
}

export async function readRecording(file: File) {
  if (file.size > maxBytes) throw new Error('size');
  return /\.(pcap|cap)$/i.test(file.name) ? usbFile(await file.arrayBuffer()) : hexLog(await file.text());
}

function encodeHex(buffer: ArrayBuffer) {
  if (buffer.byteLength > maxBytes) throw new Error('size');
  const table = Array.from({ length: 256 }, (_, i) => i.toString(16).padStart(2, '0'));
  let hex = '';
  const view = new Uint8Array(buffer);
  for (let i = 0; i < view.length; i += 4096) hex += Array.from(view.subarray(i, i + 4096), (v) => table[v]).join('');
  return hex;
}

export function exportData(buffer: ArrayBuffer): Trace {
  return fromFrames([{ us: 0, direction: 'out', hex: encodeHex(buffer) }]);
}

export function variety(frames: Frame[]) {
  return new Set(frames.map((f) => [f.direction, f.endpoint, f.channel, f.protocol, f.hex].join('/'))).size;
}

export function driverBundle(e: Evidence, d: OnboardingDossierInput, triage: OnboardingTriageResult | null,
  network: boolean, include: Action[], binaryConsent: string[] = [], projectConsent: string[] = []) {
  const transport = e.transport ?? detected(triage, network);
  const usb = triage?.diff.usb_devices;
  const device = usb?.length === 1 && ['usb','serial'].includes(transport) ? usb[0] : null;
  const recordings = include.flatMap((action) => {
    const item = e[action];
    if (!item?.trace.frames?.length) return [];
    return [item.trace, ...(action === 'connect' && item.trace.repeat ? [item.trace.repeat] : [])].map((trace,index) => {
    const frames = trace.frames!;
    const { inbound, bytes, elapsed } = fromFrames(frames);
    return { action: index ? 'connect-repeat' : transport === 'file' ? 'export' : action, source: item.source,
      markers:trace.markers,markersLimited:trace.markersLimited,
      inbound, outbound: frames.length - inbound, bytes, spanMs: elapsed, loss: 'unknown',
      distinctTransfers: variety(frames), frames: frames.map(({ direction, us, hex, endpoint, protocol, stream, seq, channel }) =>
        ({ direction, us, hex, endpoint, protocol, stream, seq, channel })) };
    });
  });
  const captures=[...recordings,...(e.sessions??[]).map((s,i)=>({action:'session-'+(i+1),source:s.source,frames:s.trace.frames??[],markers:s.trace.markers,markersLimited:s.trace.markersLimited,readings:s.readings,project:linkedProject(s,e)?.sha256,setting:s.setting}))];
  const inputs=[...captures,...(e.supplements??[]).map((x,i)=>({action:'additional-'+(i+1),frames:x.frames,source:x.format}))];
  const risks=scanPrivacy([...captures.flatMap(c=>c.frames),...(e.trials??[]).flatMap(t=>t.frames),...(e.supplements??[]).flatMap(s=>s.frames)]);
  const findings={emission:emissionStudy(inputs,e.configuration,e.projects?.filter(p=>projectConsent.includes(p.sha256))),...offlineStudy(captures),stateStudy:stateStudy(captures),risks,privateFiles:binaryConsent.length+projectConsent.length,
    sequence:captures.map(c=>c.action),method:'adjacent-250ms-most-frequent-v1'};
  const development={...findings,discovery:discovery(inputs,findings,e.configuration,transport,device?{vendor:device.vendor_id,product:device.product_id}:undefined,e.unknown)};
  return {
    development,
    schema: 'beam-bench-transfers-v1', transport,
    analysis: plan(e, d, triage, transport, include),
    coverage:coverage({...e,idle:include.includes('idle')?e.idle:undefined,connect:include.includes('connect')?e.connect:undefined},d,transport),
    parameterComparisons:e.sessions?.length && e.projects?.length ? compareSettings({...e,idle:include.includes('idle')?e.idle:undefined}) : undefined,
    projects: e.projects?.length ? projectSummary(e.projects,projectConsent) : undefined,
    sessionIndex: e.sessions?.length ? sessionIndex(e.sessions,include.includes('idle') ? e.idle?.trace.frames : undefined) : undefined,
    sessions: e.sessions?.map(s=>{
      const {trace,source,observed}=s;
      const project=linkedProject(s,e)?.sha256;
      return {project,readings:s.readings,setting:project&&Number.isFinite(s.setting?.value)?s.setting:undefined,
      source,observed,frames:trace.frames,markers:trace.markers,markersLimited:trace.markersLimited,
      analysis:inspectSession(trace,include.includes('idle') ? e.idle?.trace.frames : undefined),
    };}),
    labeledTrials: e.trials, configuration: privateSettings(e.configuration,binaryConsent), additionalEvidence: e.supplements,
    manual: d.manual_url?.trim() || undefined, model: d.brand_and_model, motion: d.motion_kind,
    travelMm: d.workspace_mm, peripherals: d.peripherals, laser: d.laser_sources,
    controller: e.controller, firmware: e.firmware, software: e.software, settings: e.settings,
    status: e.observed, priorReport: e.previous, request: e.request, build: e.build, validation: e.validation,
    usb: device ? { vendor: device.vendor_id, product: device.product_id, class: device.device_class,
      subclass: device.device_subclass, protocol: device.device_protocol,
      interfaces: device.interfaces.map(({ number, class: cls, subclass, protocol }) =>
        ({ number, class: cls, subclass, protocol })) } : undefined,
    serial: transport === 'serial' ? triage?.probe_transcript.map(({ baud, outcome }) => ({ baud, outcome })) : undefined,
    recordings,
  };
}
