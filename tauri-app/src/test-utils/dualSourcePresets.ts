// Machines with two laser sources. One Experimental preset per source where a
// command picks the source: docs/machines/creality-falcon-t1c.md and
// docs/machines/wecreat-lumos.md.
export const selectableSourcePresetCases = [
  { presetId: 'creality_falcon_t1c_450nm', name: 'Creality Falcon T1C - 450 nm', select: 'M500 D12', otherSelect: 'M500 D11', infrared: false, airOn: '', width: 120, height: 120, baud: 115200, maxSpeed: 390000, homing: false, constantPower: false, usbEvidence: false },
  { presetId: 'creality_falcon_t1c_1030nm', name: 'Creality Falcon T1C - 1030 nm', select: 'M500 D11', otherSelect: 'M500 D12', infrared: true, airOn: '', width: 120, height: 120, baud: 115200, maxSpeed: 390000, homing: false, constantPower: false, usbEvidence: false },
  { presetId: 'wecreat_lumos_455nm', name: 'WeCreat Lumos - 455 nm', select: 'M18S1', otherSelect: 'M18S0', infrared: false, airOn: '', width: 116, height: 116, baud: 1000000, maxSpeed: 240000, homing: false, constantPower: false, usbEvidence: false, origin: 'top_left' as const },
  { presetId: 'wecreat_lumos_1064nm', name: 'WeCreat Lumos - 1064 nm', select: 'M18S0', otherSelect: 'M18S1', infrared: true, airOn: '', width: 116, height: 116, baud: 1000000, maxSpeed: 240000, homing: false, constantPower: false, usbEvidence: false, origin: 'top_left' as const },
] as const;

// Reached over the network link of the USB cable, at a fixed address:
// docs/machines/xtool-f1.md.
export const xtoolF1PresetCases = [
  { presetId: 'xtool_f1_455nm', name: 'xTool F1 - 455 nm', select: 'M114S1', otherSelect: 'M114S2', infrared: false, airOn: '', width: 115, height: 115, maxSpeed: 240000, homing: false, constantPower: false, usbEvidence: false, origin: 'top_left' as const },
  { presetId: 'xtool_f1_1064nm', name: 'xTool F1 - 1064 nm', select: 'M114S2', otherSelect: 'M114S1', infrared: true, airOn: '', width: 115, height: 115, maxSpeed: 240000, homing: false, constantPower: false, usbEvidence: false, origin: 'top_left' as const },
  { presetId: 'xtool_f1_ultra_455nm', name: 'xTool F1 Ultra - 455 nm', select: 'G21', otherSelect: 'G22', infrared: false, airOn: '', width: 220, height: 220, maxSpeed: 600000, homing: false, constantPower: false, usbEvidence: false, origin: 'top_left' as const },
  { presetId: 'xtool_f1_ultra_1064nm', name: 'xTool F1 Ultra - 1064 nm', select: 'G22', otherSelect: 'G21', infrared: true, airOn: '', width: 220, height: 220, maxSpeed: 600000, homing: false, constantPower: false, usbEvidence: false, origin: 'top_left' as const },
] as const;

// The source is chosen on the machine itself, so nothing is sent to pick it.
export const machineSelectedSourcePresetCases = [
  { presetId: 'acmer_p3_ir_diode', name: 'ACMER P3 IR & Diode (10W + 2W IR)', airOn: '', width: 400, height: 390, homing: false, constantPower: false, usbEvidence: true },
] as const;
