import { useEffect, useState } from 'react';
import { save } from '@tauri-apps/plugin-dialog';
import { useTranslation } from 'react-i18next';
import { invoke } from '../../services/invoke';
import { Select } from '../shared/Select';
import { DialogButton, DialogNotice, DIALOG_TONE, dialogControlClassName } from '../shared/DialogPrimitives';

const preset = 'preset';
const levels = ['read_only', 'design', 'setup', 'full'] as const;
type Level = typeof levels[number];
type Rule = 'deny' | 'confirm' | 'allow';
export interface AgentPolicy {
  level: Level;
  overrides: Record<string, Rule>;
}
interface Access {
  policy: AgentPolicy;
  permissions: { key: string; level: Level }[];
}

export function AgentPermissions({ draft, change }: {
  draft: AgentPolicy | null;
  change: (policy: AgentPolicy) => void;
}) {
  const { t } = useTranslation();
  const [access, setAccess] = useState<Access | null>(null);
  const [error, setError] = useState('');
  const [search, setSearch] = useState('');
  const [custom, setCustom] = useState(false);
  useEffect(() => {
    let active = true;
    void invoke<Access>('get_agent_permissions').then(v => { if (active) setAccess(v); })
      .catch(e => { if (active) setError(String(e)); });
    return () => { active = false; };
  }, []);
  if (!access) return <p role="status">{error || t('dialog.settings.loading')}</p>;
  const policy = draft ?? access.policy;
  const { level, overrides } = policy;
  const text = (key: string) => t('agentAccess.' + key);
  const rules: Rule[] = ['deny', 'confirm', 'allow'];
  const label = (key: string) => text(key === 'export' ? 'export_files' : key);
  const exportPolicy = async () => {
    try {
      setError('');
      const path = await save({ title: t('agentAccess.export'), defaultPath: 'beam-bench-permissions.json', filters: [{ name: 'JSON', extensions: ['json'] }] });
      if (!path) return;
      await invoke('write_export_bytes', { path, bytes: Array.from(new TextEncoder().encode(JSON.stringify(policy, null, 2))) });
    } catch (e) {
      setError(String(e));
    }
  };
  const defaultRule = (min: Level): Rule => levels.indexOf(level) < levels.indexOf(min) ? 'deny' : level === 'full' ? 'allow' : 'confirm';
  const count = Object.keys(overrides).length;
  return (
    <div className="space-y-3 px-2 pb-4">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-body font-semibold text-bb-text">{t('agentAccess.title')}</h3>
        <DialogButton onClick={() => void exportPolicy()}>{t('agentAccess.export')}</DialogButton>
      </div>
      <p className="text-hint text-bb-text-muted">{t('agentAccess.scope')}</p>
      {error && <DialogNotice tone={DIALOG_TONE.error} role="alert">{error}</DialogNotice>}
      <div className="grid grid-cols-2 gap-2" role="group" aria-label={t('agentAccess.title')}>
        {levels.map(id => (
          <button key={id} type="button" aria-pressed={id === level} data-testid={'access-' + id}
            className={'flex flex-col gap-1 rounded-lg border px-3 py-2 text-left focus-visible:outline-bb-accent ' +
              (id === level ? 'border-bb-accent bg-bb-accent/10' : 'border-bb-border hover:bg-bb-hover')}
            onClick={() => { if (id !== level) { change({ level: id, overrides: {} }); setCustom(false); } }}>
            <span className="flex w-full items-center gap-2 text-label font-semibold text-bb-text">
              <span aria-hidden className={'h-3 w-3 shrink-0 rounded-full ' + (id === level ? 'border-[4px] border-bb-accent' : 'border border-bb-text-muted')} />
              {t('agentAccess.' + id)}
            </span>
            <span className="text-hint text-bb-text-muted">{t('agentAccess.' + id + '_help')}</span>
          </button>
        ))}
      </div>
      {count > 0 && <p className="text-hint text-bb-text-muted">{t('agentAccess.reset_note')}</p>}
      <DialogNotice tone={DIALOG_TONE.warning}>{t('agentAccess.notice')}</DialogNotice>
      <div className="flex items-center justify-between gap-2">
        <h4 className="text-label font-semibold text-bb-text">{t('agentAccess.rules')}</h4>
        <DialogButton disabled={!count} onClick={() => { change({ level, overrides: {} }); setCustom(false); }}>{t('agentAccess.clear')} ({count})</DialogButton>
      </div>
      <p className="text-hint text-bb-text-muted">{t('agentAccess.explain')}</p>
      <div className="flex flex-wrap items-center gap-3">
        <input className={dialogControlClassName + ' min-w-0 flex-1'} type="search" aria-label={t('agentAccess.search')}
          value={search} onChange={e => setSearch(e.target.value)} placeholder={t('agentAccess.search')} />
        <label className="flex items-center gap-2 text-label text-bb-text">
          <input type="checkbox" checked={custom} onChange={e => setCustom(e.target.checked)} />
          {t('agentAccess.changed')}
        </label>
      </div>
      <div className="divide-y divide-bb-border">
        {access.permissions.map(({ key, level: min }) => {
          if ((custom && !overrides[key]) || !(label(key) + ' ' + key).toLowerCase().includes(search.toLowerCase().trim())) return null;
          const base = defaultRule(min);
          return <div key={key} className="grid grid-cols-2 items-center gap-3 py-2">
            <div className="text-label text-bb-text">{label(key)}
              {key === 'raw' && <p className="mt-1 text-hint text-bb-warning-fg">{t('agentAccess.risk')}</p>}
            </div>
            <Select hideLabel wrapLabel label={label(key)} value={overrides[key] ?? 'preset'}
              options={[{ value: preset, label: t('agentAccess.preset') + ' · ' + text(base) },
                ...rules.map(value => ({ value, label: text(value) }))]}
              onChange={value => {
                const next = { ...overrides };
                if (value === 'preset') delete next[key];
                else next[key] = value as Rule;
                change({ level, overrides: next });
              }} />
          </div>;
        })}
      </div>
    </div>
  );
}
