import i18n from '../i18n';
import { lengthUnitLabel, mmToDisplay, type DisplayUnit } from './lengthUnits';

/** A length for a sentence: one decimal in mm, three in inches, with its unit. */
export function cylinderLengthText(mm: number, unit: DisplayUnit, round: (value: number) => number = Math.round): string {
  const places = unit === 'inches' ? 3 : 1;
  const scale = 10 ** places;
  // A hair of slack, so a whole number is not pushed a step by rounding noise.
  const slack = round === Math.ceil ? -1e-6 : round === Math.floor ? 1e-6 : 0;
  const value = round(mmToDisplay(mm, unit) * scale + slack) / scale;
  return `${value.toFixed(places)} ${lengthUnitLabel(unit)}`;
}

/** "Usable width: 101.4 mm", for the Laser panel and the guide on the canvas. */
export function cylinderUsableWidthLabel(reachLimitMm: number, unit: DisplayUnit): string {
  return i18n.t('panels.machine.laser.cylinder_usable_width', { width: cylinderLengthText(reachLimitMm * 2, unit) });
}
