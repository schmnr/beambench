import { describe, expect, it } from 'vitest';
import {
  isLinuxPlatform,
  isMacPlatform,
  isUsbCaptureUnsupportedPlatform,
  isWindowsPlatform,
} from './platform';

describe('platform helpers', () => {
  it('detects macOS from navigator.platform', () => {
    expect(isMacPlatform({ platform: 'MacIntel', userAgent: '' })).toBe(true);
    expect(isUsbCaptureUnsupportedPlatform({ platform: 'MacIntel', userAgent: '' })).toBe(true);
  });

  it('detects macOS from user agent fallback', () => {
    expect(isMacPlatform({ platform: 'Unknown', userAgent: 'Mozilla/5.0 (Mac OS X 14_0)' })).toBe(true);
    expect(
      isUsbCaptureUnsupportedPlatform({ platform: 'Unknown', userAgent: 'Mozilla/5.0 (Mac OS X 14_0)' }),
    ).toBe(true);
  });

  it('detects Linux from platform or user agent and marks live USB capture unsupported', () => {
    expect(isLinuxPlatform({ platform: 'Linux x86_64', userAgent: '' })).toBe(true);
    expect(isLinuxPlatform({ platform: '', userAgent: 'Mozilla/5.0 (X11; Linux x86_64)' })).toBe(true);
    expect(isUsbCaptureUnsupportedPlatform({ platform: 'Linux x86_64', userAgent: '' })).toBe(true);
  });

  it('marks Windows as supported for live USB capture', () => {
    expect(isMacPlatform({ platform: 'Win32', userAgent: 'Windows NT 10.0' })).toBe(false);
    expect(isWindowsPlatform({ platform: 'Win32', userAgent: 'Windows NT 10.0' })).toBe(true);
    expect(isUsbCaptureUnsupportedPlatform({ platform: 'Win32', userAgent: 'Windows NT 10.0' })).toBe(false);
  });

  it('does not treat Ubuntu jsdom user agents as Linux desktop browsers', () => {
    const jsdomNav = {
      platform: '',
      userAgent: 'Mozilla/5.0 (linux) AppleWebKit/537.36 (KHTML, like Gecko) jsdom/25.0.0',
    };
    expect(isLinuxPlatform(jsdomNav)).toBe(false);
    expect(isUsbCaptureUnsupportedPlatform(jsdomNav)).toBe(false);
  });
});
