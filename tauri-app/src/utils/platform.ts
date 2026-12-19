export function isMacPlatform(navigatorLike: Pick<Navigator, 'platform' | 'userAgent'> = navigator): boolean {
  const platform = navigatorLike.platform.toLowerCase();
  const userAgent = navigatorLike.userAgent.toLowerCase();
  return platform.includes('mac') || userAgent.includes('mac os x');
}

export function isNativeMenuActive(): boolean {
  return isMacPlatform();
}

export function isLinuxPlatform(navigatorLike: Pick<Navigator, 'platform' | 'userAgent'> = navigator): boolean {
  const platform = navigatorLike.platform.toLowerCase();
  const userAgent = navigatorLike.userAgent.toLowerCase();
  return platform.includes('linux') || (userAgent.includes('linux') && !userAgent.includes('jsdom'));
}

export function isWindowsPlatform(navigatorLike: Pick<Navigator, 'platform' | 'userAgent'> = navigator): boolean {
  const platform = navigatorLike.platform.toLowerCase();
  const userAgent = navigatorLike.userAgent.toLowerCase();
  return platform.includes('win') || userAgent.includes('windows');
}

/** True on macOS or Linux desktop where Windows live USB capture is unavailable. */
export function isUsbCaptureUnsupportedPlatform(
  navigatorLike: Pick<Navigator, 'platform' | 'userAgent'> = navigator,
): boolean {
  return isMacPlatform(navigatorLike) || isLinuxPlatform(navigatorLike);
}
