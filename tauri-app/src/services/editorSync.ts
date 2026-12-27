import { invoke, isTauri } from '@tauri-apps/api/core';
import { useUiStore } from '../stores/uiStore';
import { loadGrblBackups } from '../components/dialogs/grblSettingsMetadata';
import { loadRuidaBackups } from '../components/dialogs/ruidaSettingsMetadata';

const storage = {
  review: 'bb.firstUse.pending.v1',
  tone: 'bb-camera-tone',
  favorite_fonts: 'beambench.favorite-fonts',
  recent_fonts: 'beambench.recent-fonts',
  collapsed_materials: 'beam-bench.material-library.collapsed-groups',
  thumbnail_size: 'beam-bench.art-library.icon-size',
  text_defaults: 'beambench.textDefaults.v1',
};
const light = 'bb-bsl-work-light:';

function choices() {
  const values: Record<string, unknown> = {};
  function read(key: string, name: string) {
    const raw = localStorage.getItem(name);
    if (raw !== null) {
      try { values[key] = JSON.parse(raw); } catch { /* Keep the last readable copy. */ }
    }
  }
  for (const [key, name] of Object.entries(storage)) read(key, name);
  if (!('review' in values) && localStorage.getItem(storage.review) === null) values.review = null;
  values.discovery = localStorage.getItem('bb.firstUse.discovery.v1');
  for (const name of Object.keys(localStorage)) {
    if (name.startsWith('bb.firstUse.done.v1.')) values['receipt:' + name.slice('bb.firstUse.done.v1.'.length)] = localStorage.getItem(name);
    if (name.startsWith(light) && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(name.slice(light.length))) {
      read('light:' + name.slice(light.length), name);
    }
  }
  try { values.backups = { grbl: loadGrblBackups(true), ruida: loadRuidaBackups(true) }; }
  catch { /* Never replace the mirror with an unreadable history. */ }
  return values;
}

async function transfer() {
  const pending = await invoke<Record<string, unknown>>('sync_editor_choices', { choices: choices() });
  if (!Object.keys(pending).length) return;
  for (const [key, value] of Object.entries(pending)) {
    if (key === 'discovery') {
      if (value === null) localStorage.removeItem('bb.firstUse.discovery.v1');
      else if (typeof value === 'string') localStorage.setItem('bb.firstUse.discovery.v1', value);
      continue;
    }
    if (key.startsWith('receipt:')) {
      localStorage.setItem('bb.firstUse.done.v1.' + key.slice(8), String(value));
      continue;
    }
    const name = key.startsWith('light:') ? light + key.slice(6) : storage[key as keyof typeof storage];
    if (name && value === null) localStorage.removeItem(name);
    else if (name) localStorage.setItem(name, JSON.stringify(value));
    if (key === 'tone') {
      const { useCameraStore } = await import('../stores/cameraStore');
      useCameraStore.setState({ overlayTone: value as ReturnType<typeof useCameraStore.getState>['overlayTone'] });
    }
    if (key === 'review') {
      const { useFirstUse, recover } = await import('./firstUse');
      useFirstUse.setState({ review: recover() });
    }
    if (key === 'text_defaults') useUiStore.setState({ textDefaults: value as ReturnType<typeof useUiStore.getState>['textDefaults'] });
  }
  await invoke('sync_editor_choices', { choices: choices() });
}

export async function startEditorSync() {
  if (!isTauri()) return;
  let queue = Promise.resolve();
  const sync = () => {
    queue = queue.then(transfer).catch(error => console.warn('Could not sync workspace choices', error));
    return queue;
  };
  await sync();
  window.addEventListener('beambench:editor-choices', sync);
  window.addEventListener('beambench:library-preferences', sync);
}
