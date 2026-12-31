import { useEffect, useMemo, useState } from 'react';
import { Button } from '../shared/Button';
import { useTranslation } from 'react-i18next';
import { LASER_CATALOG_UPDATED } from '../../services/laserCatalog';
import { machineService } from '../../services/machineService';
import { onboardingService } from '../../services/onboardingService';
import type { MachineProfilePreset } from '../../types/machine';
import type { CatalogPreset, ControllerSetup } from '../../types/onboarding';

const builtInGalvos = [{ id: 'acmer_pm', name: 'ACMER PM', after: 'acmer_' }];

export interface GalvoOption {
  id: string;
  name: string;
  after?: string | null;
  description?: Record<string, string>;
}

type Model = Pick<MachineProfilePreset, 'name' | 'id' | 'source_capabilities'> & { firmware_type?: string };
type PresetChoice = Model & { galvo: boolean };

export function useGalvoPresets(enabled: boolean, presets: Model[]): GalvoOption[] {
  const [published, setPublished] = useState<CatalogPreset[]>([]);
  useEffect(() => {
    if (!enabled) return;
    let revision = 0;
    const load = async () => {
      const request = ++revision;
      try {
        const items = await onboardingService.catalogPresets();
        if (revision === request && Array.isArray(items)) setPublished(items);
      } catch {
        /* The bundled presets remain available offline. */
      }
    };
    void load();
    window.addEventListener(LASER_CATALOG_UPDATED, load);
    return () => {
      revision++;
      window.removeEventListener(LASER_CATALOG_UPDATED, load);
    };
  }, [enabled]);
  return useMemo(() => {
    if (!enabled) return [];
    const known = new Set([...presets, ...builtInGalvos].map((p) => p.id));
    return [...builtInGalvos, ...published.filter((p) => !known.has(p.id))];
  }, [enabled, presets, published]);
}

function words(text: string): string[] {
  return (
    text
      .normalize('NFKC')
      .toLowerCase()
      // Keep 2.5W distinct from 5W and V2+ distinct from V2.
      .replace(/(\d),(?=\d)/g, '$1.')
      .replace(/(\d)\s*w(?:atts?)?\b/g, '$1w')
      .replace(/(\S)\+(?=\s|$)/g, '$1 plus ')
      .match(/\d+\.\d+w?\b|[\p{L}\p{N}]+/gu) ?? []
  );
}

const MIN_QUERY_LENGTH = 2;

export function isPresetSearchActive(query: string) {
  return words(query).join('').length >= MIN_QUERY_LENGTH;
}

// Search by parts of a name. Never infer a controller from a name, or drop
// variant tokens such as "Pro" or "15W" to force a match.
function matchPresets(query: string, presets: Model[], galvos: Model[]) {
  const tokens = words(query);
  // Search alias only. Keep the full model and head constraints for each suggestion.
  if (tokens[0] === 'acmsr' && tokens[1] === 's1') tokens[0] = 'acmer';
  // Treat the complete head code as one token. Its 3 is not a model or wattage.
  const head = tokens.indexOf('lu1');
  if (head >= 0 && tokens[head + 1] === '3') tokens.splice(head, 2, 'lu13');
  const gm = tokens.indexOf('gm');
  if (gm >= 0 && /^(20|30|50|60)$/.test(tokens[gm + 1])) {
    tokens.splice(gm, 2, 'gm' + tokens[gm + 1]);
  }
  const nonMopa = tokens.indexOf('non');
  if (nonMopa >= 0 && tokens[nonMopa + 1] === 'mopa') tokens.splice(nonMopa, 2, 'nonmopa');
  const key = tokens.join('');
  if (key.length < MIN_QUERY_LENGTH) return [];
  const wattages = tokens.filter(token => /^\d+(?:\.\d+)?w$/.test(token));
  const matchesName = (name: string) => {
    const parts = words(name);
    // Joining model tokens must not turn "S 16W" into "S1 6W".
    if (wattages.some(watts => !parts.includes(watts))) return false;
    return (
      // A spaced model number can also be entered without the brand.
      parts.slice(1).join('') === key ||
      parts.some((_, i) => parts.slice(0, i + 1).join('') === key) ||
      tokens.every((token) => {
        if (/^\d+(?:\.\d+)?$/.test(token)) return parts.includes(token) || parts.includes(token + 'w');
        // Manuals also join model tokens, e.g. K15Pro, LE1620 and 1064nm.
        if (/\d/.test(token)) {
          return parts.includes(token) || parts.some((part, i) =>
            i + 1 < parts.length && part + parts[i + 1] === token);
        }
        return parts.some((part) => part.startsWith(token));
      })
    );
  };
  // Some base models list their supported wattages in parentheses.
  // Rank them ahead of variants without removing any search constraints.
  const rank = ({ name }: Model) => {
    if (words(name).join('') === key) return 0;
    const model = words(name.split('(', 1)[0]);
    if (model.join('') === key || model.slice(1).join('') === key) return 1;
    return 2;
  };
  const hasE3Layouts = [...presets, ...galvos].some(item => item.id === 'xlaserlab_e3_10w_150mm');
  return [
    ...presets.map((p) => ({ ...p, galvo: false, galvoMotion: ['jcz', 'bsl'].includes(p.firmware_type ?? '') })),
    ...galvos.map((p) => ({ ...p, galvo: true, galvoMotion: true })),
  ]
    .filter((p) => {
      if (p.id === 'xlaserlab_e3' && hasE3Layouts) {
        return false;
      }
      const gmPair = /\bGM30\s*\/\s*GM60\b/i;
      if (p.id === 'monport_gm_pro_mopa' && gmPair.test(p.name)) {
        // Never match the 30 W model with the 60 W source (or vice versa).
        return ['30', '60'].some(w => matchesName(`${p.name.replace(gmPair, 'GM' + w)} ${w}W`));
      }
      if (/^monport_gm(20|30|50)_pro$/.test(p.id)) return matchesName(`${p.name} nonmopa`);
      return matchesName(p.name) ||
        (p.id === 'ortur_lm2' && tokens.includes('lu13') && matchesName(`${p.name} LU13`));
    })
    .sort((a, b) => rank(a) - rank(b));
}

export function MatchList({
  query,
  presets,
  galvos,
  onChoose,
  disabled,
  galvo,
  search,
}: {
  query: string;
  presets: Model[];
  galvos: Model[];
  onChoose?: (preset: PresetChoice) => void;
  disabled?: boolean;
  galvo?: boolean;
  search?: boolean;
}) {
  const { t } = useTranslation();
  const style = 'flex w-full items-center justify-between gap-2 px-2 py-1.5 text-left';
  const matches = matchPresets(query, presets, galvos);
  const brandOnly =
    /^[\p{L}]{2,}$/u.test(query.trim()) &&
    !matches.some((p) => words(p.name).join('') === words(query).join(''));
  if (!matches.length && !brandOnly && !search) return null;
  return (
    <div className="space-y-1 text-label" aria-live="polite">
      {brandOnly && (
        <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.model_hint')}</p>
      )}
      {!matches.length && !brandOnly && (
        <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.no_preset')}</p>
      )}
      {matches.length > 0 && (
        <>
          <p className="text-hint text-bb-text-soft">{t('panels.machine.preset.title')}</p>
          {galvo && matches.every((p) => !p.galvoMotion) && (
            <p className="text-hint text-bb-warning-fg">{t('dialog.onboarding.check_motion')}</p>
          )}
          <div className="max-h-48 divide-y divide-bb-border overflow-y-auto rounded-bb-control bg-bb-bg">
            {matches.map((p) => {
              const row = (
                <>
                  <span>{p.name}</span>
                  <span className="text-hint text-bb-text-muted">
                    {t(
                      p.galvoMotion
                        ? 'dialog.onboarding.motion_galvo'
                        : 'dialog.onboarding.motion_gantry',
                    )}
                  </span>
                </>
              );
              return onChoose ? (
                <Button tone="quiet" wrap
                  key={p.id}
                  type="button"
                  className="w-full"
                  disabled={disabled}
                  onClick={() => onChoose({ id: p.id, name: p.name, galvo: p.galvo })}
                >
                  <span className="flex w-full items-center justify-between gap-2 text-left text-bb-accent">{row}</span>
                </Button>
              ) : (
                <div key={p.id} className={style}>
                  {row}
                </div>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}

export type SetupHandler = (target: ControllerSetup) => void;

export function PresetMatches({
  query,
  setup,
  galvo,
  disabled,
}: {
  query: string;
  setup?: SetupHandler;
  galvo?: boolean;
  disabled?: boolean;
}) {
  const [presets, setPresets] = useState<MachineProfilePreset[]>();
  const active = isPresetSearchActive(query);
  const galvos = useGalvoPresets(active, presets ?? []);
  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    async function load() {
      try {
        const items = await machineService.getMachineProfilePresets();
        if (!cancelled && Array.isArray(items)) setPresets(items);
      } catch {
        /* Lookup is optional. Scanning and reporting still work. */
      }
    }
    void load();
    return () => {
      cancelled = true;
    };
  }, [active]);
  if (!active) return null;
  const choose = setup && ((p: PresetChoice) => setup({ kind: 'preset', ...p }));
  return (
    <MatchList
      query={query}
      presets={presets ?? []}
      search={!!presets?.length}
      galvos={galvos}
      galvo={galvo}
      disabled={disabled}
      onChoose={choose}
    />
  );
}
