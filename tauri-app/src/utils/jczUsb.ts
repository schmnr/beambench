import type { JczUsbDeviceInfo } from '../types/machine';

export function jczUsbDeviceId(device: JczUsbDeviceInfo): string {
  if (device.port_numbers.length === 0) {
    return `usb-bus-${device.bus_id}-address-${device.device_address}`;
  }
  return `usb-bus-${device.bus_id}-ports-${device.port_numbers.join('.')}`;
}

export function jczUsbDeviceLabel(device: JczUsbDeviceInfo): string {
  const name = device.product?.trim() || device.manufacturer?.trim() || 'JCZ LMC';
  return `${name}: ${jczUsbDeviceId(device)}`;
}
