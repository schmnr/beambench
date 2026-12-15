import { describe, expect, it } from 'vitest';
import { addTrial, suggestTrial, reuseControls, contrast, phases, type Trial } from './laserEvidenceTrials';
import { supportReport } from './laserEvidence';

function files(bytes: string[]) {
  return bytes.map((hex, i): Trial => ({ task: 'width', phase: phases[i], source: 'export',
    frames: [{ direction: 'out', hex, us: 0 }] }));
}
describe('labeled comparisons', () => {
  it('ignores variable fields and locates the repeatable change', () => {
    const result = contrast(files(['000501','000502','000a03','000a04']), 'width');
    expect(result.offsets[0]).toMatchObject({ stable: 1, variable: 1, offsets: [1] });
    expect(result.repeatedPatterns).toBe(0);
    expect(result.causalMeaningVerified).toBe(false);
  });
  it('avoids comparing offsets after a length change', () => {
    const result = contrast(files(['01','01','0102','0102']), 'width');
    expect(result.comparable).toBe(false);
    expect(result.offsets).toHaveLength(0);
  });
  it('does not infer repeatability from a single example', () => {
    const result = contrast(files(['01','01','02']), 'width');
    expect(result.repeatedPatterns).toBeNull();
    expect(result.missing).toEqual(['b2']);
  });
  it('subtracts routine patterns without sharing trial payloads', () => {
    const trials = files(['01','01','abcd','abcd']).map((v): Trial => ({ ...v, task: 'waitStop', source: 'log' }));
    const result = contrast(trials, 'waitStop', [{ us: 20, direction: 'out', hex: 'abcd', endpoint: 2 }]);
    expect(result.repeatedPatterns).toBe(1);
    expect(result.outsideBackground).toBe(0);
    expect(supportReport({ trials },null,false)).toEqual(supportReport({},null,false));
    expect(JSON.stringify(result)).not.toContain('abcd');
  });
  it('rejects mixed sources, oversize inputs and keeps other phases on replacement', () => {
    const trials = files(['01','01']);
    expect(() => addTrial(trials, { ...trials[0], source: 'log' })).toThrow();
    expect(() => addTrial(trials, { ...trials[0], frames: Array(8193).fill(trials[0].frames[0]) })).toThrow();
    expect(addTrial(trials, trials[0])).toHaveLength(2);
  });
  it('does not compare offsets for ambiguous packet groups', () => {
    const data = files(['01','01','02','02']);
    data[2].frames.push({ direction: 'out', hex: '03', us: 1 });
    expect(contrast(data, 'width').ambiguous).toBe(1);
    expect(contrast(data, 'width').offsets).toEqual([]);
  });
});

describe('optional guidance', () => {
  it('resumes partial studies and skips completed or unavailable tasks', () => {
    const set = files(['01','01','02','02']);
    expect(suggestTrial([],true,[])).toBe('refresh');
    expect(suggestTrial(set.slice(0,1),true,[])).toBe('width');
    expect(suggestTrial(set,false,[])).toBe('position');
    expect(suggestTrial(set,true,['refresh','position'])).toBeUndefined();
  });
  it('shares only unchanged A exports and never replaces an existing sample', () => {
    const rows = files(['01','02','03','04']);
    const both = reuseControls(rows,'position');
    expect(both.slice(4).map((x) => x.frames[0].hex)).toEqual(['01','02']);
    expect(reuseControls(both,'position')).toBe(both);
    expect(reuseControls(rows,'pause')).toBe(rows);
  });
});
