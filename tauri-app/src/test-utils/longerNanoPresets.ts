// Experimental Longer Nano configurations: docs/machines/longer-nano.md.
export const longerNanoPresetCases = [
  { presetId: 'longer_nano_6w', name: 'Longer Nano 6W', airOn: '', width: 100, height: 100, baud: 921600, maxSpeed: 300000, homing: false, constantPower: true, usbEvidence: false },
  { presetId: 'longer_nano_pro_12w', name: 'Longer Nano Pro 12W', airOn: '', width: 100, height: 100, baud: 921600, maxSpeed: 300000, homing: false, constantPower: true, usbEvidence: false },
] as const;
