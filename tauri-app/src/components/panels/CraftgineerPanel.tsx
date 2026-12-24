import { ToolButton } from '../shared/ToolButton';
import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  inOrder,
  libraryService,
  type FoundFile,
  type LibraryProvider,
  type LibraryCollection,
  type LibraryFile,
  type MissingFile,
} from '../../services/connectedLibraryService';
import { libraryStore } from '../../stores/connectedLibraryStore';
import { useProjectStore } from '../../stores/projectStore';
import { RefreshCw, ArrowLeft, Search } from '../../icons';
import { Button } from '../shared/Button';
import { EmptyState } from '../shared/EmptyState';
import { Toggle } from '../shared/Toggle';
import { DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';
/** One result: a pack or a file (mockup panel card on the input well). */
const card =
  'flex min-w-0 flex-col gap-2 rounded-bb-control bg-bb-surface-2 p-2 shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]';
/** Packs shown above the designs when their name matches a search. */
const MAX_NAMED_PACKS = 4;
function Preview({ file, provider }: { file: LibraryFile; provider: LibraryProvider }) {
  const [src, setSrc] = useState<string>();
  const node = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let active = true;
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return;
      observer.disconnect();
      void libraryService(provider)
        .thumbnail(file)
        .then((value) => {
          if (active) setSrc(value);
        })
        .catch((error) => {
          if (active) libraryStore(provider).getState().reject(String(error));
        });
    });
    if (node.current) observer.observe(node.current);
    return () => {
      active = false;
      observer.disconnect();
    };
  }, [file, provider]);
  return (
    <div
      ref={node}
      className="flex h-28 items-center justify-center overflow-hidden rounded-bb-control bg-white"
    >
      {src && <img src={src} alt="" className="max-h-full max-w-full object-contain" />}
    </div>
  );
}
export function CraftgineerPanel({
  connections = false,
  provider = 'craftgineer',
  compactConnection = false,
  onBrowseLibrary,
}: {
  connections?: boolean;
  provider?: LibraryProvider;
  compactConnection?: boolean;
  onBrowseLibrary?: () => void;
}) {
  const { t } = useTranslation();
  const prefix = provider === 'craftgineer' ? 'connected_library' : 'printcutcarve_library';
  const service = libraryService(provider);
  const useConnection = libraryStore(provider);
  const { status, busy, connecting, rememberChoice, setRememberChoice, error, generation, restore, connect, cancel, disconnect } = useConnection();
  const account = status?.account;
  const needsCleanup = error?.includes('wallet_cleanup_required') ?? false;
  // What is in the box, which the list only follows after a pause or Enter.
  const [typed, setTyped] = useState('');
  const [q, setQ] = useState('');
  const [packQuery, setPackQuery] = useState('');
  const [collection, setCollection] = useState<LibraryCollection | null>(null);
  const [collections, setCollections] = useState<LibraryCollection[]>([]);
  const [files, setFiles] = useState<LibraryFile[]>([]);
  const [unavailable, setUnavailable] = useState<{ id: string; name: string; reason: string }[]>(
    [],
  );
  const [found, setFound] = useState<(FoundFile | MissingFile)[]>([]);
  // The website refused a design search although the account said it was available.
  const [searchOff, setSearchOff] = useState(false);
  const [cursor, setCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [refresh, setRefresh] = useState(0);
  const sequence = useRef(0);
  const inserting = useRef(false);
  const fetchedAt = useRef(0);
  const hasProject = useProjectStore((s) => !!s.project);
  const packs = provider === 'printcutcarve' && !collection;
  const query = packs ? packQuery : q;
  const setQuery = packs ? setPackQuery : setQ;
  const canSearch = provider === 'printcutcarve' && !!account?.capabilities?.search && !searchOff;
  const searchText = canSearch ? query.trim() : '';
  useEffect(() => {
    setCollection(null);
    setTyped('');
    setQ('');
    setPackQuery('');
  }, [account?.account.id, provider]);
  useEffect(() => setSearchOff(false), [account]);
  useEffect(() => {
    const text = typed.trim();
    if (typed === query || (canSearch && text === query.trim())) return;
    // A design search can cost the website a lookup, so it never runs on half-typed words.
    if (canSearch && text && text.length < 3) return;
    const timer = setTimeout(() => setQuery(typed), !canSearch ? 300 : text ? 800 : 0);
    return () => clearTimeout(timer);
  }, [typed, query, canSearch, setQuery]);
  useEffect(() => {
    const current = useConnection.getState();
    if (connections && !needsCleanup && !current.status && !current.busy) void restore();
  }, [connections, needsCleanup, restore, useConnection]);
  useEffect(() => {
    const own = ++sequence.current;
    setFiles([]);
    setFound([]);
    setCollections([]);
    setUnavailable([]);
    setCursor(null);
    setMessage(null);
    if (connections || !account || account.access !== 'active') {
      setLoading(false);
      return;
    }
    setLoading(true);
    const timer = setTimeout(() => {
      const load = async () => {
        try {
          if (searchText) {
            const [result, named] = await Promise.all([
              service.search(searchText, null, collection?.id ?? null),
              // The designs matter more: show them even if the pack names can't be looked up.
              packs ? service.collections(searchText).catch(() => null) : null,
            ]);
            if (own !== sequence.current || result.accountId !== account.account.id) return;
            if (named?.accountId === account.account.id)
              setCollections(named.collections.slice(0, MAX_NAMED_PACKS));
            setFound(inOrder(result));
            setCursor(result.nextCursor);
          } else if (packs) {
            const result = await service.collections(query);
            if (own !== sequence.current || result.accountId !== account.account.id) return;
            setCollections(result.collections);
            setCursor(result.nextCursor);
          } else {
            const result = await service.files(query, null, collection?.id ?? null);
            if (own !== sequence.current || result.accountId !== account.account.id) return;
            setFiles(result.files);
            setUnavailable(result.unavailableFiles ?? []);
            setCursor(result.nextCursor);
          }
          fetchedAt.current = Date.now();
        } catch (error) {
          if (own === sequence.current) {
            if (searchText && String(error).includes('not_found')) {
              setSearchOff(true);
              return;
            }
            setMessage(String(error));
            useConnection.getState().reject(String(error));
          }
        } finally {
          if (own === sequence.current) setLoading(false);
        }
      };
      void load();
    }, 0);
    return () => {
      clearTimeout(timer);
      if (sequence.current === own) sequence.current = own + 1;
    };
  }, [query, searchText, refresh, generation, account, connections, packs, collection, service, useConnection]);
  useEffect(() => {
    if (connections || !account) return;
    const onFocus = () => {
      if (Date.now() - fetchedAt.current < 30_000) return;
      fetchedAt.current = Date.now();
      void restore();
      setRefresh((value) => value + 1);
    };
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, [account, connections, restore]);
  const showError = (value: string) => {
    const known = [
      'subscription_required',
      'invalid_token',
      'revision_conflict',
      'access_denied',
      'connection_timeout',
      'wallet_cleanup_required',
      'revocation_pending',
      'rate_limited',
      ...(provider === 'printcutcarve'
        ? ['file_too_large', 'unsupported_media_type', 'not_found']
        : []),
    ];
    const code =
      known.find((code) => value.includes(code)) ??
      (value.includes('stale_document') ? 'stale_document' : 'unavailable');
    return t(`${prefix}.errors.${code}`);
  };
  const openWebsite = () => {
    void service.openWebsite(collection?.slug ?? null).catch((error) => setMessage(String(error)));
  };
  const more = async () => {
    const own = sequence.current;
    setLoading(true);
    try {
      if (searchText) {
        const result = await service.search(searchText, cursor, collection?.id ?? null);
        if (own === sequence.current && result.accountId === account?.account.id) {
          setFound((old) => {
            const shown = new Set(old.map((item) => item.id));
            return [...old, ...inOrder(result).filter((item) => !shown.has(item.id))];
          });
          setCursor(result.nextCursor);
        }
      } else if (packs) {
        const result = await service.collections(query, cursor);
        if (own === sequence.current && result.accountId === account?.account.id) {
          setCollections((old) => [...old, ...result.collections]);
          setCursor(result.nextCursor);
        }
      } else {
        const result = await service.files(query, cursor, collection?.id ?? null);
        if (own === sequence.current && result.accountId === account?.account.id) {
          setFiles((old) => [...old, ...result.files]);
          setUnavailable((old) => [...old, ...(result.unavailableFiles ?? [])]);
          setCursor(result.nextCursor);
        }
      }
    } catch (error) {
      if (own === sequence.current) {
        setMessage(String(error));
        useConnection.getState().reject(String(error));
      }
    } finally {
      if (own === sequence.current) setLoading(false);
    }
  };
  const insert = async (file: LibraryFile) => {
    if (inserting.current) return;
    inserting.current = true;
    const own = sequence.current;
    setLoading(true);
    setMessage(null);
    try {
      await useProjectStore.getState().importConnectedLibraryFile(provider, file);
    } catch (error) {
      if (own === sequence.current) {
        setMessage(String(error));
        useConnection.getState().reject(String(error));
      }
    } finally {
      inserting.current = false;
      if (own === sequence.current) setLoading(false);
    }
  };
  const fileCard = (file: LibraryFile, showPack = false) => (
    <div key={`${generation}:${file.id}:${file.revision}`} className={card}>
      <Preview provider={provider} file={file} />
      <p className="m-0 break-words" data-testid="library-item-name">{file.name}</p>
      {showPack && file.collection && (
        <p className="m-0 break-words text-hint text-bb-text-muted">{file.collection.name}</p>
      )}
      <Button tone="tint" disabled={loading || !hasProject} onClick={() => void insert(file)}>
        {t(`${prefix}.insert`)}
      </Button>
    </div>
  );
  const missingCard = (file: { id: string; name: string; reason: string }) => (
    <div key={file.id} className={card}>
      <p className="m-0 break-words" data-testid="library-item-name">{file.name}</p>
      <p className="m-0 text-hint text-bb-text-muted">
        {file.reason === 'file_too_large'
          ? t(`${prefix}.errors.file_too_large`)
          : t(`${prefix}.unavailable_file`)}
      </p>
      <Button tone="quiet" wrap onClick={openWebsite}>
        {t(`${prefix}.website`)}
      </Button>
    </div>
  );
  const best = found.filter((item) => item.matched);
  const others = found.filter((item) => !item.matched);
  const groups = [
    { items: best, heading: 'results_best' },
    { items: others, heading: best.length ? 'results_more' : 'results_closest' },
  ].filter((group) => group.items.length);
  const boxLabel = packs ? (canSearch ? 'design_search' : 'pack_search') : 'search';
  return (
    <section className="flex flex-col gap-3 px-3.5 py-3 text-label text-bb-text" aria-label={t(`${prefix}.title`)}>
      {connections && (
        <>
          <h2 className="m-0 text-title text-bb-text">{t(`${prefix}.title`)}</h2>
          {(!compactConnection || !account) && (
            <p className="m-0 text-hint text-bb-text-muted">{t(`${prefix}.${compactConnection ? 'connect_help' : 'disclosure'}`)}</p>
          )}
          {account && (
            <p className="m-0 break-words text-bb-text-soft">
              {t(`${prefix}.account`, { account: account.account.displayName ?? account.account.id })}
            </p>
          )}
          {account && !status?.walletUnavailable && (
            <p className="m-0 text-hint text-bb-text-muted">
              {t(status?.remembered ? 'connected_accounts.remembered' : 'connected_accounts.session_only')}
            </p>
          )}
          {!account && !needsCleanup && (
            <Toggle
              label={t(`${prefix}.remember`)}
              checked={rememberChoice}
              disabled={busy}
              onChange={setRememberChoice}
            />
          )}
          <div className="flex flex-wrap gap-2">
            {account || needsCleanup ? (
              <Button disabled={busy} onClick={() => void disconnect()}>
                {t(`${prefix}.disconnect`)}
              </Button>
            ) : (
              <Button tone="primary" disabled={busy} onClick={() => void connect(rememberChoice)}>
                {t(`${prefix}.connect`)}
              </Button>
            )}
            {busy && connecting && (
              <Button onClick={() => void cancel()}>{t('common.cancel')}</Button>
            )}
            {account && onBrowseLibrary && (
              <Button onClick={onBrowseLibrary}>{t(`${prefix}.browse`)}</Button>
            )}
            {!account && error && (
              <ToolButton label={t(`${prefix}.refresh`)} icon={<RefreshCw size={16} aria-hidden />}
                disabled={busy} onClick={() => void restore()} />
            )}
          </div>
          {account && status?.walletUnavailable && (
            <DialogNotice tone={DIALOG_TONE.warning}>{t(`${prefix}.session_only`)}</DialogNotice>
          )}
        </>
      )}
      {!connections && account && (
        <p className="m-0 break-words text-hint text-bb-text-muted">
          {t(`${prefix}.account`, { account: account.account.displayName ?? account.account.id })}
        </p>
      )}
      {account?.access === 'subscription_required' && (
        <p className="m-0 rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-3 py-2 text-bb-warning-fg">
          {t(`${prefix}.errors.subscription_required`)}
        </p>
      )}
      {(error || message) && (
        <DialogNotice tone={DIALOG_TONE.error} role="alert">{showError(error ?? message!)}</DialogNotice>
      )}
      {busy && (
        <p role="status" className="m-0 text-hint text-bb-text-muted">
          {t(connecting ? `${prefix}.waiting` : 'common.loading')}
        </p>
      )}
      {!connections && account?.access === 'active' && (
        <>
          {collection && (
            <div className="flex flex-col items-start gap-2">
              <Button tone="quiet" icon={<ArrowLeft size={16} />} onClick={() => {
                setCollection(null);
                setTyped(packQuery);
              }}>
                {t(`${prefix}.back_to_packs`)}
              </Button>
              <h2 className="m-0 text-title text-bb-text">{collection.name}</h2>
            </div>
          )}
          <div className="flex gap-2">
            <div className="flex h-bb-control min-w-0 flex-1 items-center gap-2 rounded-bb-control bg-bb-input px-2 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]">
              <Search size={16} className="shrink-0 text-bb-text-muted" aria-hidden />
              <input aria-label={t(`${prefix}.${boxLabel}`)}
                placeholder={t(`${prefix}.${boxLabel}`)}
                value={typed}
                onChange={(e) => setTyped(e.target.value)}
                onKeyDown={(e) => {
                  // Keys typed here belong to the field: none reach the canvas or app shortcuts.
                  e.stopPropagation();
                  // While composing, Enter only picks a character. Safari's engine reports that as 229.
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing && e.keyCode !== 229) setQuery(typed);
                }}
                maxLength={120}
                className="min-w-0 flex-1 bg-transparent text-label text-bb-text placeholder:text-bb-text-muted"
              />
            </div>
            <ToolButton label={t(`${prefix}.refresh`)} icon={<RefreshCw size={16} aria-hidden />}
              disabled={loading}
              onClick={() => {
                void restore();
                setRefresh((old) => old + 1);
              }} />
          </div>
          {!hasProject && (!packs || searchText) && <p className="m-0 text-hint text-bb-text-muted">{t(`${prefix}.open_project`)}</p>}
          {!loading &&
            !(collections.length + files.length + unavailable.length + found.length) &&
            !message && (
              <EmptyState title={searchText
                ? t(`${prefix}.results_none`, { text: searchText })
                : t(`${prefix}.${packs ? 'empty_packs' : 'empty'}`)} />
            )}
          <div className="grid grid-cols-2 gap-3 empty:hidden">
            {collections.map((item) => (
              <div key={item.id} className={card}>
                {item.preview && <Preview provider={provider} file={item.preview} />}
                <p className="m-0 break-words" data-testid="library-item-name">{item.name}</p>
                <p className="m-0 text-hint text-bb-text-muted">
                  {t(`${prefix}.file_count`, { count: item.fileCount })}
                </p>
                <Button
                  onClick={() => {
                    setCollection(item);
                    setTyped('');
                    setQ('');
                  }}
                >
                  {t('menus.file.open')}
                </Button>
              </div>
            ))}
            {files.map((file) => fileCard(file))}
            {unavailable.map(missingCard)}
          </div>
          {groups.map(({ items, heading }) => (
            <div key={heading} className="flex flex-col gap-3">
              <h3 className="m-0 break-words text-title text-bb-text">
                {t(`${prefix}.${heading}`, { text: searchText })}
              </h3>
              <div className="grid grid-cols-2 gap-3">
                {items.map((item) => ('reason' in item ? missingCard(item) : fileCard(item, packs)))}
              </div>
            </div>
          ))}
          {loading && <p role="status" className="m-0 text-hint text-bb-text-muted">{t('common.loading')}</p>}
          {cursor && (
            <Button className="self-start" disabled={loading} onClick={() => void more()}>
              {t(`${prefix}.more`)}
            </Button>
          )}
          {provider === 'printcutcarve' && (
            <Button className="self-start" tone="quiet" onClick={openWebsite}>
              {t(`${prefix}.website`)}
            </Button>
          )}
        </>
      )}
    </section>
  );
}
