import { useEffect, useState } from 'react';
import { Download, Trash2 } from 'lucide-react';
import { Button, Callout, ProgressBar, Section } from './ui';
import { formatBytes } from '../lib/format';

interface Manifest { revision: string; bytes: number; count: number }
const scope = () => new URL('./', location.href);
const cachePrefix = () => 'dogubako-offline:' + encodeURIComponent(scope().href) + ':';
const hasCopy = (rev: string) => caches.match(new URL('offline.json', scope()), { cacheName: cachePrefix() + rev });
const workerURL = () => new URL('offline-worker.js', scope());

function owned(worker: ServiceWorker | null | undefined) {
  if (!worker) return null;
  const url = new URL(worker.scriptURL);
  return url.origin + url.pathname === workerURL().href ? url.searchParams.get('v') : null;
}

async function registration() {
  const reg = await navigator.serviceWorker.getRegistration(scope().href);
  return reg?.scope === scope().href ? reg : undefined;
}

function waitForActivation(worker: ServiceWorker) {
  return new Promise<void>((resolve, reject) => {
    function changed() {
      if (worker.state !== 'activated' && worker.state !== 'redundant') return;
      worker.removeEventListener('statechange', changed);
      if (worker.state === 'activated') resolve();
      else reject(new Error('The offline copy could not be saved. Check available storage and retry.'));
    }
    worker.addEventListener('statechange', changed);
    changed();
  });
}

export function OfflineAccess() {
  const [manifest, setManifest] = useState<Manifest>();
  const [installed, setInstalled] = useState<string | null>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const supported = !!navigator.serviceWorker && !!globalThis.caches && !!globalThis.crypto?.subtle;
  useEffect(() => {
    if (!supported) return;
    const abort = new AbortController();
    const load = async () => {
      const res = await fetch(new URL('offline.json', scope()), { cache: 'no-store', credentials: 'omit', signal: abort.signal });
      if (!res.ok) throw Error('Could not load the offline file list.');
      const m = await res.json() as Manifest;
      if (!/^[a-f0-9]{64}$/.test(m.revision) || !Number.isSafeInteger(m.bytes) || m.bytes <= 0) throw Error('Invalid offline file list.');
      const reg = await registration();
      if (abort.signal.aborted) return;
      setManifest(m);
      const rev = owned(reg?.active);
      setInstalled(rev && await hasCopy(rev) ? rev : null);
    };
    void load().catch(err => { if (!abort.signal.aborted) setError(String(err.message || err)); });
    return () => abort.abort();
  }, [supported, attempt]);
  useEffect(() => {
    if (!supported || !manifest) return;
    const onMessage = (e: MessageEvent) => {
      if (e.data?.type !== 'dogubako-offline' || e.data.revision !== manifest.revision) return;
      if (e.data.installed) { setInstalled(manifest.revision); setProgress(null); }
      else if (e.data.error) { setError(e.data.error); setProgress(null); }
      else if (typeof e.data.completed === 'number') setProgress(e.data.completed);
    };
    navigator.serviceWorker.addEventListener('message', onMessage);
    return () => navigator.serviceWorker.removeEventListener('message', onMessage);
  }, [manifest, supported]);

  const save = async () => {
    if (!manifest) return;
    setProgress(0);
    setError('');
    try {
      const prior = await registration();
      const existing = prior?.active || prior?.waiting || prior?.installing;
      if (existing && !owned(existing)) throw Error('Another application manages offline storage at this address.');
      const url = workerURL();
      url.searchParams.set('v', manifest.revision);
      // The browser can evict storage while retaining a registration. Reinstall the same build in that case.
      if (owned(prior?.active) === manifest.revision && !(await hasCopy(manifest.revision))) {
        url.searchParams.set('install', Date.now().toString(36));
      }
      const reg = await navigator.serviceWorker.register(url, { scope: scope().href, updateViaCache: 'none' });
      const worker = [reg.installing, reg.waiting, reg.active].find(w => owned(w) === manifest.revision);
      if (!worker) throw Error('The static build changed. Reload this page and try again.');
      await waitForActivation(worker);
      setInstalled(manifest.revision);
    } catch (err) {
      setError(prev => prev || (err instanceof Error ? err.message : String(err)));
    } finally { setProgress(null); }
  };
  const remove = async () => {
    try {
      const reg = await registration();
      if (reg && owned(reg.active)) await reg.unregister();
      const prefix = cachePrefix();
      await Promise.all((await caches.keys()).filter(k => k.startsWith(prefix)).map(k => caches.delete(k)));
      setInstalled(null);
      setError('');
    } catch (err) { setError(err instanceof Error ? err.message : String(err)); }
  };

  return <Section title="Offline access">
    <div className="settings-card">
      <div className="setting-row">
        <div className="setting-text">
          <span className="setting-label">Offline copy</span>
          <span className="setting-desc">{!supported ? 'Offline access requires HTTPS or localhost and browser storage.'
            : manifest ? `${manifest.count} app files, ${formatBytes(manifest.bytes)} (${manifest.bytes.toLocaleString()} bytes). ${installed === manifest.revision ? 'Ready to use offline.' : 'Save the app and its tool engines to use this address offline.'}`
              : error ? 'Offline file list unavailable.' : 'Loading the offline file list…'}</span>
        </div>
        {!manifest && error && <Button size="sm" onClick={() => { setError(''); setAttempt(n => n + 1); }}>Retry</Button>}
        {manifest && <div className="setting-control">
          {installed !== manifest.revision && <Button size="sm" icon={Download} disabled={progress !== null} onClick={() => void save()}>{installed ? 'Update offline copy' : 'Save offline copy'}</Button>}
          {installed && <Button size="sm" icon={Trash2} disabled={progress !== null} onClick={() => void remove()}>Remove offline copy</Button>}
        </div>}
      </div>
      {manifest && progress !== null && <ProgressBar value={progress / manifest.bytes} label="Saving offline copy" />}
      {error && <Callout tone="danger">{error}</Callout>}
    </div>
  </Section>;
}
