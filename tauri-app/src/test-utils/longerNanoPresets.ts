// Experimental Longer Nano configurations: docs/machines/longer-nano.md.
export const longerNanoPresetCases = [
  { presetId: 'longer_nano_6w', name: 'Longer Nano 6W', airOn: '', width: 100, height: 100, baud: 921600, maxSpeed: 300000, homing: false, constantPower: true, usbEvidence: false },
  { presetId: 'longer_nano_pro_12w', name: 'Longer Nano Pro 12W', airOn: '', width: 100, height: 100, baud: 921600, maxSpeed: 300000, homing: false, constantPower: true, usbEvidence: false },
] as const;

// One preset per laser source. The firmware calls the infrared source "red".
export const longerNanoDuoPresetCases = [
  { presetId: 'longer_nano_duo_450nm', name: 'Longer Nano Duo - 450 nm', laserType: 'blue', otherLaserType: 'red', airOn: '', width: 160, height: 140, baud: 921600, maxSpeed: 600000, homing: false, constantPower: true, usbEvidence: false },
  { presetId: 'longer_nano_duo_1064nm', name: 'Longer Nano Duo - 1064 nm', laserType: 'red', otherLaserType: 'blue', airOn: '', width: 160, height: 140, baud: 921600, maxSpeed: 600000, homing: false, constantPower: true, usbEvidence: false },
] as const;
