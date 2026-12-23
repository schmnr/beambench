import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronRight } from '../../icons';
import { Select } from '../shared/Select';
import { Button } from '../shared/Button';
import { RUIDA_MAGIC_KEYS } from '../../types/machine';

interface RuidaMagicKeyFieldProps {
  value: number | null | undefined;
  disabled?: boolean;
  onChange: (key: number | null) => void;
}

function formatHexKey(key: number): string {
  return `0x${key.toString(16).toUpperCase().padStart(2, '0')}`;
}

/**
 * Expandable secondary protocol swizzle key selector for Ruida Ethernet/UDP and
 * USB serial connections. Kept collapsed by default when using standard `0x88`
 * so typical Ruida setups stay uncluttered.
 */
export function RuidaMagicKeyField({
  value,
  disabled = false,
  onChange,
}: RuidaMagicKeyFieldProps) {
  const { t } = useTranslation();
  const effectiveKey = value ?? 0x88;
  const isNonDefault = value != null && value !== 0x88;
  const [expanded, setExpanded] = useState(isNonDefault);
  const isOpen = expanded || isNonDefault;

  const options = RUIDA_MAGIC_KEYS.map((key) => {
    const hex = formatHexKey(key);
    if (key === 0x88) {
      return {
        value: String(key),
        label: t('controller_choice.ruida_magic_key_standard', { key: hex }),
      };
    }
    if (key === 0x11) {
      return {
        value: String(key),
        label: t('controller_choice.ruida_magic_key_alt', { key: hex }),
      };
    }
    return {
      value: String(key),
      label: t('controller_choice.ruida_magic_key_other', { key: hex }),
    };
  });

  return (
    <div
      data-testid="ruida-magic-key-section"
      className="rounded-bb-control border border-bb-border/60 bg-bb-surface-alt/40 px-2.5 py-1.5"
    >
      <Button
        tone="quiet"
        data-testid="ruida-magic-key-toggle"
        aria-expanded={isOpen}
        onClick={() => setExpanded((current) => !current)}
        className="flex w-full items-center justify-between gap-2 text-left text-label text-bb-text-muted hover:text-bb-text"
      >
        <span className="flex items-center gap-1.5">
          {isOpen ? <ChevronDown size={13} aria-hidden /> : <ChevronRight size={13} aria-hidden />}
          <span>{t('controller_choice.ruida_magic_key_label')}</span>
        </span>
        <span className="font-mono text-hint text-bb-text-soft">{formatHexKey(effectiveKey)}</span>
      </Button>

      {isOpen && (
        <div className="mt-2 space-y-1.5" data-testid="ruida-magic-key-controls">
          <Select
            testId="ruida-magic-key-select"
            label={t('controller_choice.ruida_magic_key_label')}
            value={String(effectiveKey)}
            options={options}
            disabled={disabled}
            onChange={(raw) => {
              const parsed = Number(raw);
              if (Number.isInteger(parsed)) {
                onChange(parsed === 0x88 ? null : parsed);
              }
            }}
          />
          <p className="m-0 text-hint text-bb-text-muted">
            {t('controller_choice.ruida_magic_key_hint')}
          </p>
        </div>
      )}
    </div>
  );
}
