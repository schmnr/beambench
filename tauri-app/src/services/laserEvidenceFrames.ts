import { ownerSpecs } from './laserEvidence';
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
  protocol?: 'TCP' | 'UDP'; servicePort?: number; seq?: number | null; stream?: number; channel?: string;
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

// Read one little-endian interface. Never attach host metadata or options.
export function usbFile(buffer: ArrayBuffer): Trace {
  const v = new DataView(buffer);
  const u32 = (i: number) => v.getUint32(i, true);
  const u16 = (i: number) => v.getUint16(i, true);
  const byte = (i: number) => v.getUint8(i);
  if (buffer.byteLength > maxBytes || buffer.byteLength < 24) throw new Error('size');
  const frames: Frame[] = [];
  let device: number | undefined;
  let start: number | undefined;
  let link = 0;
  function packet(h: number, n: number, time: number) {
    let header: number, endpoint: number, type: number, id: number;
    if (link === 249) {
      if (n < 27 || u16(h) < 27 || u16(h) > n) throw new Error('header');
      header = u16(h);
      id = u32(h + 17);
      type = byte(h + 22);
      endpoint = byte(h + 21);
      if (n - header !== u32(h + 23) || u32(h + 10) !== 0) throw new Error('transfer');
    } else if (link === 189 || link === 220) {
      header = link === 189 ? 48 : 64;
      if (n < header || u32(h + 36) !== n - header) throw new Error('usbmon');
      id = u16(h + 12) * 256 + byte(h + 11);
      type = byte(h + 9);
      endpoint = byte(h + 10);
      // usbmon records both submission and completion. Only one carries data.
      if (n > header && (byte(h + 15) !== 0 || byte(h + 8) !== (endpoint & 128 ? 67 : 83)
        || n - header !== u32(h + 32))) throw new Error('incomplete');
    } else throw new Error('link');
    device ??= id;
    if (id !== device) throw new Error('device');
    if (n === header) return;
    if (type === 2 && link === 249 && header >= 28 && byte(h + 27) === 0 &&
      n - header >= 8 && (byte(h + header) & 0x60) === 0x40) endpoint = 0;
    else if (![1, 3].includes(type)) return;
    if (frames.length >= 8192 || !Number.isSafeInteger(time)) throw new Error('transfer');
    start ??= time;
    frames.push({ us: time - start, direction: endpoint & 128 ? 'in' : 'out', endpoint,
      hex: encodeHex(buffer.slice(h + header, h + n)) });
  }
  if (u32(0) === 0x0a0d0d0a) {
    let units = 1_000_000;
    for (let i = 0; i < v.byteLength;) {
      const kind = u32(i), length = u32(i + 4), end = i + length;
      if (length < 12 || length % 4 || end > v.byteLength || u32(end - 4) !== length) throw new Error('block');
      if (kind === 0x0a0d0d0a) {
        if (i !== 0 || length < 28 || u32(i + 8) !== 0x1a2b3c4d) throw new Error('section');
      } else if (kind === 1) {
        if (link || length < 20) throw new Error('interface');
        link = u16(i + 8);
        for (let j = i + 16; j < end - 4;) {
          const option = u16(j), size = u16(j + 2);
          if (j + 4 + size > end - 4) throw new Error('option');
          if (option === 9) {
            if (size !== 1 || ![6, 9].includes(byte(j + 4))) throw new Error('resolution');
            units = 10 ** byte(j + 4);
          }
          j += 4 + Math.ceil(size / 4) * 4;
        }
      } else if (kind === 6) {
        const n = u32(i + 20);
        if (length < 32 || u32(i + 8) !== 0 || n !== u32(i + 24) || n > length - 32) throw new Error('packet');
        const stamp = (BigInt(u32(i + 12)) << 32n) + BigInt(u32(i + 16));
        packet(i + 28, n, Number(stamp / BigInt(units / 1_000_000)));
      } else if (kind === 2 || kind === 3) throw new Error('unsupported packet');
      i = end;
    }
  } else {
    if (u32(0) !== 0xa1b2c3d4) throw new Error('format');
    link = u32(20);
    for (let i = 24; i < v.byteLength;) {
      const n = u32(i + 8);
      if (i + 16 + n > v.byteLength || n !== u32(i + 12) || u32(i + 4) >= 1000000) throw new Error('packet');
      packet(i + 16, n, u32(i) * 1000000 + u32(i + 4));
      i += 16 + n;
    }
  }
  return fromFrames(frames);
}

export async function readRecording(file: import('./laserEvidenceArchive').EvidenceFile) {
  if (file.size > maxBytes) throw new Error('size');
  return /\.(pcap|pcapng|cap)$/i.test(file.name) ? usbFile(await file.arrayBuffer()) : hexLog(await file.text());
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
      distinctTransfers: variety(frames), frames: frames.map(({ direction, us, hex, endpoint, protocol, servicePort, stream, seq, channel }) =>
        ({ direction, us, hex, endpoint, protocol, servicePort, stream, seq, channel })) };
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
    ownerReported: ownerSpecs(e.ownerSpecs),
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
      source,observed,offlineCheck:trace.offlineCheck,frames:trace.frames,markers:trace.markers,markersLimited:trace.markersLimited,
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
    serial: transport === 'serial' ? triage?.probe_transcript.map(({ baud, sent, outcome }) => ({ baud, sent, outcome })) : undefined,
    recordings,
  };
}
