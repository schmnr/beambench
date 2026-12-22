import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  AlignVerticalJustifyCenter,
  AlignVerticalJustifyEnd,
  AlignVerticalJustifyStart,
  Bold,
  ChevronRight,
  Italic,
} from '../../icons';
import { appService } from '../../services/appService';
import { useAppStore } from '../../stores/appStore';
import type {
  TextAlignment,
  TextAlignmentV,
  TextCirclePlacement,
  TextLayoutMode,
  TextTransformStyle,
} from '../../types/project';
import {
  displayToMm,
  labelWithUnit,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';
import { IconToggleButton } from '../shared/IconToggleButton';
import { NumberInput } from '../shared/NumberInput';
import { Section } from '../shared/Panel';
import { SegmentedControl } from '../shared/SegmentedControl';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { INSPECTOR_BLOCK_SECTION_CLASS } from '../shared/panelAppearance';
import { FontPicker } from './FontPicker';
import {
  activeTextShape,
  circleCurveToDegrees,
  circleDegreesToCurve,
  circlePlacementFromParts,
  circlePlacementParts,
  DEFAULT_BEND_RADIUS_MM,
  DEFAULT_TEXT_SHAPE_STRENGTH,
  signedTextShapeValue,
  textShapeSupportsDistort,
  textShapeUsesEnvelopeStrength,
  type TextShapeMode,
} from './textShapeMode';

const CONTROL_WIDTH_CLASS = 'w-40';
const ALIGN_LEFT: TextAlignment = 'left';
const ALIGN_CENTER: TextAlignment = 'center';
const ALIGN_RIGHT: TextAlignment = 'right';
const ALIGN_TOP: TextAlignmentV = 'top';
const ALIGN_MIDDLE: TextAlignmentV = 'middle';
const ALIGN_BOTTOM: TextAlignmentV = 'bottom';
const CIRCLE_TOP = 'top' as const;
const CIRCLE_BOTTOM = 'bottom' as const;
const CIRCLE_OUTSIDE = 'outside' as const;
const CIRCLE_INSIDE = 'inside' as const;
const WIDTH_AUTO = 'auto' as const;
const WIDTH_FIXED = 'fixed' as const;
const DIRECTION_NORMAL = 'normal' as const;
const DIRECTION_REVERSE = 'reverse' as const;
const ICON_SIZE = 16;

const fallbackFonts = ['Arial', 'Helvetica', 'sans-serif', 'serif', 'monospace'];
let cachedSystemFonts: string[] | null = null;

export interface TextControlValue {
  font_family: string;
  font_size_mm: number;
  alignment: TextAlignment;
  alignment_v: TextAlignmentV;
  bold: boolean;
  italic: boolean;
  upper_case: boolean;
  welded: boolean;
  h_spacing: number;
  v_spacing: number;
  layout_mode: TextLayoutMode;
  on_path: boolean;
  path_offset: number;
  distort: boolean;
  rtl: boolean;
  bend_radius: number;
  transform_style: TextTransformStyle;
  transform_curve: number;
  circle_placement: TextCirclePlacement;
  max_width: number | null;
  squeeze: boolean;
}

interface TextControlsProps {
  value: TextControlValue;
  onPatch: (patch: Partial<TextControlValue>) => void;
  onShapeChange: (shape: TextShapeMode) => void;
  pathControls?: ReactNode;
  creationMode?: boolean;
}

function useSystemFonts(currentFont: string): string[] {
  const [fonts, setFonts] = useState<string[]>(() => cachedSystemFonts ?? []);
  useEffect(() => {
    if (cachedSystemFonts && cachedSystemFonts.length > 0) {
      setFonts(cachedSystemFonts);
      return;
    }
    let mounted = true;
    void appService.getSystemFonts().then((loaded) => {
      if (loaded.length > 0 && !import.meta.env.VITEST) {
        cachedSystemFonts = loaded;
      }
      if (mounted) setFonts(loaded);
    }).catch(() => {
      // Generic fallback families remain available if enumeration fails.
    });
    return () => { mounted = false; };
  }, []);
  return useMemo(() => Array.from(new Set([currentFont, ...(fonts.length ? fonts : fallbackFonts)])), [currentFont, fonts]);
}

/** A text block heading inside the text card: a Section flush with the card, with a hairline above. */
function InspectorGroup({ title, children }: { title: string; children: ReactNode }) {
  return <Section title={title} className={INSPECTOR_BLOCK_SECTION_CLASS}>{children}</Section>;
}

/** Label on the left, a fixed-width control on the right (the Size and Shape field width). */
function ControlRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-h-bb-control items-center justify-between gap-2">
      <span className="min-w-0 text-label text-bb-text-muted">{label}</span>
      <div className={`${CONTROL_WIDTH_CLASS} shrink-0`}>{children}</div>
    </div>
  );
}

export function TextControls({ value, onPatch, onShapeChange, pathControls, creationMode = false }: TextControlsProps) {
  const { t } = useTranslation();
  const displayUnit = useAppStore((state) => state.settings?.display_unit) ?? 'mm';
  const unitLabel = lengthUnitLabel(displayUnit);
  const systemFonts = useSystemFonts(value.font_family);
  const shape = activeTextShape(value);
  const fixedWidth = (value.max_width ?? 0) > 0;
  const advancedActive = shape !== 'straight';
  const [advancedOpen, setAdvancedOpen] = useState(advancedActive);

  useEffect(() => {
    if (advancedActive) setAdvancedOpen(true);
  }, [advancedActive]);

  const shapeOptions = [
    ['straight', t('panels.text_properties.layout_straight')],
    ['bend', t('panels.text_properties.layout_bend')],
    ...(!creationMode ? [['path', t('panels.text_properties.layout_path')]] : []),
    ['arch', t('panels.text_properties.transform_arch')],
    ['rise', t('panels.text_properties.transform_rise')],
    ['wave', t('panels.text_properties.transform_wave')],
    ['flag', t('panels.text_properties.transform_flag')],
    ['angle', t('panels.text_properties.transform_angle')],
    ['circle', t('panels.text_properties.transform_circle')],
  ].map(([optionValue, label]) => ({ value: optionValue, label }));
  const directionValue = shape === 'bend' ? value.bend_radius : value.transform_curve;
  const reverseDirection = directionValue < 0;
  const circlePlacement = circlePlacementParts(value.circle_placement);
  const supportsDistort = textShapeSupportsDistort(shape);
  const usesEnvelopeStrength = textShapeUsesEnvelopeStrength(shape);

  const textTypeControls = (
    <InspectorGroup title={t('panels.text_properties.text_box')}>
      <ControlRow label={t('panels.text_properties.width_mode')}>
        <SegmentedControl
          label={t('panels.text_properties.width_mode')}
          value={fixedWidth ? WIDTH_FIXED : WIDTH_AUTO}
          options={[
            { value: WIDTH_AUTO, label: t('panels.text_properties.auto_width') },
            { value: WIDTH_FIXED, label: t('panels.text_properties.fixed_width') },
          ]}
          onChange={(mode) => onPatch(mode === WIDTH_AUTO
            ? { max_width: null, squeeze: false }
            : { max_width: value.max_width && value.max_width > 0 ? value.max_width : Math.max(40, value.font_size_mm * 6) })}
        />
      </ControlRow>
      {fixedWidth ? (
        <>
          <NumberInput commit="blur"
            label={labelWithUnit(t('panels.text_properties.box_width'), unitLabel)}
            value={roundDisplayLength(mmToDisplay(value.max_width!, displayUnit), displayUnit)}
            onChange={(width) => onPatch({ max_width: Math.max(0.1, displayToMm(width, displayUnit)) })}
            min={mmToDisplay(0.1, displayUnit)}
            step={lengthStep(displayUnit)}
            inputWidthClassName={CONTROL_WIDTH_CLASS}
          />
          <Toggle label={t('panels.text_properties.squeeze_to_fit')} checked={value.squeeze} onChange={(squeeze) => onPatch({ squeeze })} />
        </>
      ) : null}
    </InspectorGroup>
  );

  return (
    <div className="flex flex-col">
      {creationMode ? textTypeControls : null}
      <InspectorGroup title={t('panels.text_properties.typography')}>
        <FontPicker
          label={t('panels.text_properties.font')}
          value={value.font_family}
          fonts={systemFonts}
          onChange={(font_family) => onPatch({ font_family })}
          searchLabel={t('panels.text_properties.search_fonts')}
          recentLabel={t('panels.text_properties.recent_fonts')}
          favoritesLabel={t('panels.text_properties.favorite_fonts')}
          allFontsLabel={t('panels.text_properties.all_fonts')}
          noFontsFoundLabel={t('panels.text_properties.no_fonts_found')}
          favoriteFontLabel={t('panels.text_properties.favorite_font')}
          unfavoriteFontLabel={t('panels.text_properties.unfavorite_font')}
        />
        <NumberInput commit="blur"
          label={labelWithUnit(t('panels.text_properties.size_mm'), unitLabel)}
          value={roundDisplayLength(mmToDisplay(value.font_size_mm, displayUnit), displayUnit)}
          onChange={(fontSize) => onPatch({ font_size_mm: displayToMm(fontSize, displayUnit) })}
          min={mmToDisplay(0.1, displayUnit)}
          max={mmToDisplay(2000, displayUnit)}
          step={lengthStep(displayUnit, 0.5, 0.02)}
          inputWidthClassName={CONTROL_WIDTH_CLASS}
        />
        <div className="flex min-h-bb-control items-center justify-between gap-2">
          <span className="min-w-0 text-label text-bb-text-muted">{t('panels.text_properties.style')}</span>
          <div role="group" aria-label={t('panels.text_properties.style')} className="flex shrink-0 gap-1">
            <IconToggleButton
              active={value.bold}
              label={t('panels.text_properties.bold')}
              icon={<Bold size={ICON_SIZE} />}
              inactiveIcon={<Bold size={ICON_SIZE} />}
              onClick={() => onPatch({ bold: !value.bold, italic: value.italic })}
            />
            <IconToggleButton
              active={value.italic}
              label={t('panels.text_properties.italic')}
              icon={<Italic size={ICON_SIZE} />}
              inactiveIcon={<Italic size={ICON_SIZE} />}
              onClick={() => onPatch({ bold: value.bold, italic: !value.italic })}
            />
          </div>
        </div>
        <Toggle
          label={t('panels.text_properties.uppercase')}
          checked={value.upper_case}
          onChange={(upper_case) => onPatch({ upper_case })}
        />
      </InspectorGroup>

      <InspectorGroup title={t('panels.text_properties.alignment_spacing')}>
        {shape === 'straight' ? (
          <>
            <ControlRow label={t('panels.text_properties.align')}>
              <SegmentedControl
                label={t('panels.text_properties.align')}
                value={value.alignment}
                options={[
                  { value: ALIGN_LEFT, label: <AlignLeft size={ICON_SIZE} />, ariaLabel: t('panels.text_properties.align_left') },
                  { value: ALIGN_CENTER, label: <AlignCenter size={ICON_SIZE} />, ariaLabel: t('panels.text_properties.align_center') },
                  { value: ALIGN_RIGHT, label: <AlignRight size={ICON_SIZE} />, ariaLabel: t('panels.text_properties.align_right') },
                ]}
                onChange={(alignment) => onPatch({ alignment })}
              />
            </ControlRow>
            <ControlRow label={t('panels.text_properties.v_align')}>
              <SegmentedControl
                label={t('panels.text_properties.v_align')}
                value={value.alignment_v}
                options={[
                  { value: ALIGN_TOP, label: <AlignVerticalJustifyStart size={ICON_SIZE} />, ariaLabel: t('panels.text_properties.align_top') },
                  { value: ALIGN_MIDDLE, label: <AlignVerticalJustifyCenter size={ICON_SIZE} />, ariaLabel: t('panels.text_properties.align_middle') },
                  { value: ALIGN_BOTTOM, label: <AlignVerticalJustifyEnd size={ICON_SIZE} />, ariaLabel: t('panels.text_properties.align_bottom') },
                ]}
                onChange={(alignment_v) => onPatch({ alignment_v })}
              />
            </ControlRow>
          </>
        ) : null}
        <NumberInput commit="blur"
          label={labelWithUnit(t('panels.text_properties.tracking'), unitLabel)}
          value={roundDisplayLength(mmToDisplay(value.h_spacing, displayUnit), displayUnit)}
          onChange={(tracking) => onPatch({ h_spacing: displayToMm(tracking, displayUnit) })}
          step={lengthStep(displayUnit)}
          inputWidthClassName={CONTROL_WIDTH_CLASS}
        />
        <NumberInput commit="blur"
          label={labelWithUnit(t('panels.text_properties.line_spacing'), unitLabel)}
          value={roundDisplayLength(mmToDisplay(value.v_spacing, displayUnit), displayUnit)}
          onChange={(lineSpacing) => onPatch({ v_spacing: displayToMm(lineSpacing, displayUnit) })}
          step={lengthStep(displayUnit)}
          inputWidthClassName={CONTROL_WIDTH_CLASS}
          disabled={shape === 'bend' || shape === 'path' || shape === 'arch' || shape === 'circle'}
        />
        <Toggle label={t('panels.text_properties.rtl')} checked={value.rtl} onChange={(rtl) => onPatch({ rtl })} />
      </InspectorGroup>

      {!creationMode ? textTypeControls : null}

      <details
        className="group pt-[9px] shadow-[inset_0_1px_0_rgb(var(--bb-border))]"
        open={advancedOpen}
        onToggle={(event) => setAdvancedOpen(event.currentTarget.open)}
      >
        <summary className="flex min-h-[18px] cursor-pointer list-none items-center gap-1 text-label font-medium text-bb-text-muted hover:text-bb-text">
          <ChevronRight size={ICON_SIZE} className="shrink-0 transition-transform duration-150 group-open:rotate-90" />
          {t('panels.text_properties.advanced_shape')}
        </summary>
        <div className="flex flex-col gap-[7px] pt-[7px]">
          <Select
            label={t('panels.properties.shape')}
            value={shape}
            options={shapeOptions}
            onChange={(nextShape) => onShapeChange(nextShape as TextShapeMode)}
            selectClassName={CONTROL_WIDTH_CLASS}
          />
          {shape === 'path' ? pathControls : null}
          {shape === 'path' || shape === 'bend' ? (
            <NumberInput commit="blur"
              label={labelWithUnit(t('panels.text_properties.baseline_offset'), unitLabel)}
              value={roundDisplayLength(mmToDisplay(value.path_offset, displayUnit), displayUnit)}
              onChange={(pathOffset) => onPatch({ path_offset: displayToMm(pathOffset, displayUnit) })}
              step={lengthStep(displayUnit)}
              inputWidthClassName={CONTROL_WIDTH_CLASS}
            />
          ) : null}
          {shape === 'bend' ? (
            <NumberInput commit="blur"
              label={labelWithUnit(t('panels.text_properties.bend_radius'), unitLabel)}
              value={roundDisplayLength(mmToDisplay(Math.abs(value.bend_radius), displayUnit), displayUnit)}
              onChange={(bendRadius) => onPatch({
                bend_radius: signedTextShapeValue(
                  displayToMm(bendRadius, displayUnit),
                  reverseDirection,
                  DEFAULT_BEND_RADIUS_MM,
                ),
              })}
              min={mmToDisplay(0.1, displayUnit)}
              step={lengthStep(displayUnit, 5, 0.2)}
              inputWidthClassName={CONTROL_WIDTH_CLASS}
            />
          ) : null}
          {(shape === 'bend' || usesEnvelopeStrength) ? (
            <ControlRow label={t('dialog.offset.direction')}>
              <SegmentedControl
                label={t('dialog.offset.direction')}
                value={reverseDirection ? DIRECTION_REVERSE : DIRECTION_NORMAL}
                options={[
                  { value: DIRECTION_NORMAL, label: t('panels.text_properties.direction_normal') },
                  { value: DIRECTION_REVERSE, label: t('panels.text_properties.direction_reverse') },
                ]}
                onChange={(direction) => {
                  const reverse = direction === DIRECTION_REVERSE;
                  onPatch(shape === 'bend'
                    ? { bend_radius: signedTextShapeValue(value.bend_radius, reverse, DEFAULT_BEND_RADIUS_MM) }
                    : { transform_curve: signedTextShapeValue(value.transform_curve, reverse, DEFAULT_TEXT_SHAPE_STRENGTH) });
                }}
              />
            </ControlRow>
          ) : null}
          {usesEnvelopeStrength ? (
            <NumberInput commit="blur"
              label={t('panels.text_properties.strength')}
              value={Math.abs(value.transform_curve)}
              onChange={(strength) => onPatch({
                transform_curve: signedTextShapeValue(strength, reverseDirection, DEFAULT_TEXT_SHAPE_STRENGTH),
              })}
              min={1}
              max={100}
              step={1}
              inputWidthClassName={CONTROL_WIDTH_CLASS}
            />
          ) : null}
          {shape === 'circle' ? (
            <>
              <NumberInput commit="blur"
                label={t('panels.text_properties.arc_span')}
                value={circleCurveToDegrees(value.transform_curve)}
                onChange={(degrees) => onPatch({ transform_curve: circleDegreesToCurve(degrees) })}
                min={45}
                max={315}
                step={5}
                inputWidthClassName={CONTROL_WIDTH_CLASS}
              />
              <ControlRow label={t('panels.text_properties.circle_position')}>
                <SegmentedControl
                  label={t('panels.text_properties.circle_position')}
                  value={circlePlacement.vertical}
                  options={[
                    { value: CIRCLE_TOP, label: t('panels.text_properties.circle_top') },
                    { value: CIRCLE_BOTTOM, label: t('panels.text_properties.circle_bottom') },
                  ]}
                  onChange={(vertical) => onPatch({ circle_placement: circlePlacementFromParts(vertical, circlePlacement.side) })}
                />
              </ControlRow>
              <ControlRow label={t('panels.text_properties.circle_side')}>
                <SegmentedControl
                  label={t('panels.text_properties.circle_side')}
                  value={circlePlacement.side}
                  options={[
                    { value: CIRCLE_OUTSIDE, label: t('panels.text_properties.circle_outside') },
                    { value: CIRCLE_INSIDE, label: t('panels.text_properties.circle_inside') },
                  ]}
                  onChange={(side) => onPatch({ circle_placement: circlePlacementFromParts(circlePlacement.vertical, side) })}
                />
              </ControlRow>
            </>
          ) : null}
          {supportsDistort ? (
            <Toggle
              label={t('panels.text_properties.distort')}
              checked={value.distort}
              onChange={(distort) => onPatch({ distort })}
            />
          ) : null}
        </div>
      </details>

      <InspectorGroup title={t('panels.text_properties.laser_output')}>
        <Toggle label={t('panels.text_properties.weld')} checked={value.welded} onChange={(welded) => onPatch({ welded })} />
      </InspectorGroup>
    </div>
  );
}
