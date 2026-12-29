import type { SessionState } from '../types/machine';
import { isMacPlatform } from './platform';

// Controller connection-form policy for DeviceSettingsDialog: transport
// constants, host placeholders, the driver-family default-port toggle, and
// endpoint validation. Extracted as named constants (no bare 23/50200
// literals) and pure, unit-tested functions.

export const SERIAL_TRANSPORT = 'serial' as const;
export const NETWORK_TRANSPORT = 'tcp' as const;
export const USB_TRANSPORT = 'usb_packet' as const;
export type ConnectionTransportKind =
  | typeof SERIAL_TRANSPORT
  | typeof NETWORK_TRANSPORT
  | typeof USB_TRANSPORT;

export const RUIDA_HOST_PLACEHOLDER = '192.168.1.100';
export const LASERPECKER_HOST_PLACEHOLDER = '192.168.253.1';
export const XTOOL_M1_WINDOWS_LINUX_HOST = '201.234.3.1';
export const XTOOL_M1_MAC_HOST = '201.234.4.1';
export const XTOOL_V2_DEFAULT_HOST = '201.234.3.1';
export const GCODE_HOST_PLACEHOLDER = 'fluidnc.local';
/** The xTool F1 and F1 Ultra take G-code over the network link their USB cable provides. */
export const XTOOL_F1_HOST = '201.234.3.1';

/** Ruida controllers listen on UDP 50200; G-code network controllers on Telnet 23. */
export const RUIDA_DEFAULT_PORT = 50200;
export const LASERPECKER_DEFAULT_PORT = 8888;
export const XTOOL_M1_DEFAULT_PORT = 8080;
export const XTOOL_D1_DEFAULT_PORT = 8080;
export const XTOOL_V2_DEFAULT_PORT = 28900;
export const ALIENCELL_WIFI_DEFAULT_PORT = 6688;
export const GCODE_DEFAULT_PORT = 23;
export const XTOOL_F1_GCODE_PORT = 8780;
export const LONGER_RAY5_PORT = 8080;
export const LONGER_RAY5_MINI_PORT = 8847;

/** The network port a G-code laser listens on, where its maker doesn't use Telnet. */
export function gcodePortForPreset(presetId: string | null | undefined): number {
  if (presetId === 'longer_ray5_mini' || presetId === 'longer_ray5_minis_5_5w_10w') return LONGER_RAY5_MINI_PORT;
  if (presetId === 'longer_ray5_5w' || presetId === 'longer_ray5_10w') return LONGER_RAY5_PORT;
  return GCODE_DEFAULT_PORT;
}

export function isXtoolF1Preset(presetId: string | null | undefined): boolean {
  return presetId?.startsWith('xtool_f1_') ?? false;
}

export type NetworkControllerKind =
  | 'gcode'
  | 'laserpecker'
  | 'xtool_m1'
  | 'xtool_d1'
  | 'xtool_v2'
  | 'ruida'
  | 'aliencell_wifi';

function defaultPortForController(controller: NetworkControllerKind): number {
  if (controller === 'laserpecker') return LASERPECKER_DEFAULT_PORT;
  if (controller === 'xtool_d1') return XTOOL_D1_DEFAULT_PORT;
  if (controller === 'xtool_m1') return XTOOL_M1_DEFAULT_PORT;
  if (controller === 'xtool_v2') return XTOOL_V2_DEFAULT_PORT;
  if (controller === 'ruida') return RUIDA_DEFAULT_PORT;
  if (controller === 'aliencell_wifi') return ALIENCELL_WIFI_DEFAULT_PORT;
  return GCODE_DEFAULT_PORT;
}

export function xtoolM1DefaultHost(
  navigatorLike: Pick<Navigator, 'platform' | 'userAgent'> = navigator,
): string {
  return isMacPlatform(navigatorLike) ? XTOOL_M1_MAC_HOST : XTOOL_M1_WINDOWS_LINUX_HOST;
}

export const ACTIVE_CONNECTION_STATES: SessionState[] = ['ready', 'running', 'paused', 'alarm'];

/**
 * Swap the network port between the driver-family defaults when the driver
 * selection changes, preserving any custom port the user typed.
 */
export function defaultPortForDriverSwitch(
  current: number,
  previousController: NetworkControllerKind,
  nextController: NetworkControllerKind,
): number {
  if (current !== defaultPortForController(previousController)) return current;
  return defaultPortForController(nextController);
}

export interface NormalizedNetworkEndpoint {
  host: string;
  port: number;
}

/**
 * Accept a host copied as `host:port` while leaving bare IPv6 addresses intact.
 * A bracketed IPv6 endpoint such as `[fe80::1]:8080` is also supported.
 */
export function normalizeNetworkEndpoint(
  hostInput: string,
  fallbackPort: number,
): NormalizedNetworkEndpoint {
  const value = hostInput.trim();
  const bracketed = /^\[([^\]]+)](?::(\d+))?$/.exec(value);
  if (bracketed) {
    return {
      host: bracketed[1],
      port: bracketed[2] === undefined ? fallbackPort : Number(bracketed[2]),
    };
  }

  if ((value.match(/:/g) ?? []).length === 1) {
    const separator = value.lastIndexOf(':');
    const host = value.slice(0, separator).trim();
    const portText = value.slice(separator + 1).trim();
    if (host !== '' && /^\d+$/.test(portText)) {
      return { host, port: Number(portText) };
    }
  }

  return { host: value, port: fallbackPort };
}

/** Whether the connection form has a usable endpoint for the chosen transport. */
export function connectionEndpointMissing(
  transportKind: ConnectionTransportKind,
  networkHost: string,
  networkPort: number,
  selectedUsbDeviceId: string,
  selectedPort: string,
): boolean {
  if (transportKind === NETWORK_TRANSPORT) {
    return (
      networkHost.trim() === '' ||
      !Number.isInteger(networkPort) ||
      networkPort < 1 ||
      networkPort > 65535
    );
  }
  if (transportKind === USB_TRANSPORT) {
    return selectedUsbDeviceId === '';
  }
  return selectedPort === '';
}
