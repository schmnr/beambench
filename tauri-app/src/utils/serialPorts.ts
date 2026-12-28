import type { PortInfo } from '../types/machine';

const LIKELY_USB_SERIAL_TERMS = [
  'usbserial',
  'usbmodem',
  'wchusbserial',
  'slab_usbtouart',
  'silicon labs',
  'cp210',
  'ch340',
  'ch341',
  'ftdi',
  'arduino',
  'grbl',
  'ttyusb',
  'ttyacm',
];

const NON_MACHINE_SERIAL_TERMS = [
  'debug-console',
  'bluetooth',
  'headphone',
  'hands-free',
  'incoming-port',
];

type SerialCandidate = Pick<PortInfo, 'port_name'> & {
  vid?: number | null;
  pid?: number | null;
  manufacturer?: string | null;
  description?: string | null;
};

function portSearchText(port: SerialCandidate): string {
  return [
    port.port_name,
    port.description,
    port.manufacturer,
  ].join(' ').toLowerCase();
}

function compactPortDetails(port: PortInfo): string[] {
  const details = [port.description, port.manufacturer]
    .map((value) => value.trim())
    .filter(Boolean);
  return Array.from(new Set(details));
}

function macSerialSuffix(portName: string, prefix: '/dev/cu.' | '/dev/tty.'): string | null {
  return portName.startsWith(prefix) ? portName.slice(prefix.length) : null;
}

export function hasCuTwin(port: Pick<PortInfo, 'port_name'>, ports: readonly Pick<PortInfo, 'port_name'>[]): boolean {
  const ttySuffix = macSerialSuffix(port.port_name, '/dev/tty.');
  if (!ttySuffix) return false;
  return ports.some((candidate) => macSerialSuffix(candidate.port_name, '/dev/cu.') === ttySuffix);
}

export function isLikelyUsbSerialPort(port: SerialCandidate): boolean {
  const text = portSearchText(port);
  if (isMacSystemPort(port.port_name) || NON_MACHINE_SERIAL_TERMS.some(term => text.includes(term))) return false;
  return (port.vid != null && port.pid != null) || LIKELY_USB_SERIAL_TERMS.some((term) => text.includes(term));
}

export function isMacSystemPort(name: string): boolean {
  return /^\/dev\/(?:cu|tty)\.(?:blth|bluetooth-incoming-port|debug-console)$/i.test(name);
}

export function isObviousNonMachineSerialPort(port: SerialCandidate): boolean {
  const name = port.port_name.toLowerCase();
  const text = portSearchText(port);

  if (isMacSystemPort(name) || NON_MACHINE_SERIAL_TERMS.some(term => text.includes(term))) return true;
  return name.startsWith('/dev/tty.') && !isLikelyUsbSerialPort(port);
}

export function serialPortLabel(port: PortInfo): string {
  const details = compactPortDetails(port);
  const detailText = details.length > 0 ? ` - ${details.join(' / ')}` : '';
  const hint = isLikelyUsbSerialPort(port) ? ' (USB serial)' : '';
  return `${port.port_name}${detailText}${hint}`;
}

export function visibleSerialPorts(
  ports: PortInfo[],
  showAllPorts: boolean,
  selectedPort?: string | null,
): PortInfo[] {
  if (showAllPorts) return ports;
  return ports.filter((port) => (
    port.port_name === selectedPort ||
    (!isObviousNonMachineSerialPort(port) && !hasCuTwin(port, ports))
  ));
}

export function hiddenSerialPortCount(
  ports: PortInfo[],
  selectedPort?: string | null,
): number {
  return ports.filter((port) => (
    port.port_name !== selectedPort &&
    (isObviousNonMachineSerialPort(port) || hasCuTwin(port, ports))
  )).length;
}

export function preferredSerialPortName(ports: readonly SerialCandidate[]): string | null {
  const candidates = ports.filter(port => !hasCuTwin(port, ports) &&
    !isObviousNonMachineSerialPort(port) && isLikelyUsbSerialPort(port));
  return candidates.length === 1 ? candidates[0].port_name : null;
}

// Discovery already narrowed the list to newly attached ports. macOS also
// publishes Bluetooth services as callout devices, sometimes as PCI Serial.
export function discoveredSerialPortName(ports: readonly SerialCandidate[]): string | null {
  const distinct = ports.filter(port => !hasCuTwin(port, ports) && !isObviousNonMachineSerialPort(port));
  if (distinct.length !== 1) return null;
  const [port] = distinct;
  if (/^\/dev\/(?:cu|tty)\./.test(port.port_name)) return preferredSerialPortName(distinct);
  return port.port_name;
}
