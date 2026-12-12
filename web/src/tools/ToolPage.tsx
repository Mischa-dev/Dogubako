import { Suspense, lazy, useEffect, useMemo, useRef, useState } from 'react';
import {
  Pin, Cpu, Server, Globe, Brain, Plug, TriangleAlert, Package, ShieldAlert, LayoutPanelLeft, ListChecks, FlaskConical,
} from 'lucide-react';
import type { ToolInfo } from '../lib/types';
import { touchesFiles } from '../lib/format';
import { useApp } from '../lib/app';
import { href, useRoute } from '../lib/router';
import { ToolTopRow } from './ToolTopRow';
import { favorites as favStore, pushRecent, toggleFavorite, useStore } from '../lib/store';
import { Button, Callout, CopyButton, Segmented, Spinner, cx } from '../components/ui';
import { errorText } from '../lib/errors';
import { toast } from '../components/toast';
import { NotFound } from '../pages/NotFound';
import { GenericTool } from './GenericTool';
import { GetMissing, downloadOffers } from '../components/GetMissing';
import type { FileItem } from '../lib/schema';
import { ModeHandoff } from './modeHandoff';

/** Props every special editor gets. The visual editors (crop, redact) lay
 *  themselves out like the generic tool page, so they take the panel head and
 *  footer too; the others keep their own layout under a standalone head. */
export interface SpecialProps { tool: ToolInfo; jobId?: string | null; head?: React.ReactNode; meta?: React.ReactNode }

/** Specials that sit in the shared tool-page layout (stage, settings panel, result). */
const STAGED = new Set(['face-redact', 'crop']);

const SPECIAL: Record<string, React.LazyExoticComponent<React.ComponentType<SpecialProps>>> = {
  'face-redact': lazy(() => import('./special/FaceRedact')),
  crop: lazy(() => import('./special/Crop')),
  regex: lazy(() => import('./special/Regex')),
  qr: lazy(() => import('./special/Qr')),
  color: lazy(() => import('./special/ColorTool')),
  system: lazy(() => import('./special/SystemDash')),
  diff: lazy(() => import('./special/DiffTool')),
};

export function specialUiFor(tool: ToolInfo): string | null {
  if (tool.id === 'image.face_detect') return 'face-redact';
  if (tool.ui && tool.ui in SPECIAL) return tool.ui;
  return null;
}

export default function ToolPage({ toolId }: { toolId: string }) {
  const { toolMap } = useApp();
  // Keep a tool a reload removed on screen, so a run in progress isn't cancelled by unmounting.
  const last = useRef<ToolInfo | undefined>(undefined);
  const live = toolMap.get(toolId);
  if (live) last.current = live;
  const shown = live ?? (last.current?.id === toolId ? last.current : undefined);
  const removed = !live && !!shown;
  const tool = useMemo(
    () => (shown && removed ? { ...shown, availability: { ...shown.availability, available: false, reason: 'This tool was removed' } } : shown),
    [shown, removed],
  );
  const route = useRoute();
  const jobId = route.query.get('job');
  useEffect(() => { if (tool) pushRecent(tool.id); }, [tool]);
  if (!tool || tool.permitted === false) return <NotFound />;
  return <ToolPageInner tool={tool} jobId={jobId} removed={removed} />;
}

function ToolPageInner({ tool, jobId, removed }: { tool: ToolInfo; jobId: string | null; removed: boolean }) {
  const special = specialUiFor(tool);
  const [mode, setMode] = useState<'editor' | 'form'>('editor');
  const Special = special && mode === 'editor' ? SPECIAL[special] : null;
  const root = useRef<HTMLDivElement>(null);
  const active = useRef<{ files: readonly FileItem[]; busy: boolean }>({ files: [], busy: false });
  const [busy, setBusy] = useState(false);
  const [batch, setBatch] = useState(false);
  const [handoff, setHandoff] = useState<{ files: readonly FileItem[]; fromJob: string | null }>();
  const input = handoff?.fromJob === jobId ? handoff.files : undefined;
  const modeState = useMemo(() => ({
    input,
    report: (state: typeof active.current) => {
      active.current = state;
      setBusy(state.busy);
      setBatch(state.files.length > 1);
    },
  }), [input]);
  const changeMode = (next: typeof mode) => {
    if (next === mode || active.current.busy || (next === 'editor' && active.current.files.length > 1)) return;
    setHandoff({ files: active.current.files, fromJob: jobId });
    setMode(next);
  };
  // Switching a restored job's view should not reopen that historical job
  // and overwrite the active file again, even when the user cleared it.
  const restoreJob = input === undefined ? jobId : null;

  const staged = !!special && STAGED.has(special);
  const uiSwitch = staged && (
    <div className="ui-switch">
      <Segmented<'editor' | 'form'>
        size="sm"
        label="Interface"
        value={mode}
        onChange={changeMode}
        options={[
          { value: 'editor', label: 'Visual', icon: LayoutPanelLeft, disabled: mode !== 'editor' && (busy || batch) },
          { value: 'form', label: 'All options', icon: ListChecks, disabled: busy && mode !== 'form' },
        ]}
      />
      {busy ? <small className="muted">Switch views when the current operation finishes.</small>
        : batch && <small className="muted">Visual works with one file at a time.</small>}
    </div>
  );
  const head = <ToolHead tool={tool}>{uiSwitch}</ToolHead>;

  return (
    <div className={cx('page tool-page', tool.ui === 'live' && 'is-live', Special && !staged && 'is-special')} ref={root}>
      <ToolTopRow tool={tool} />
      <Availability tool={tool} removed={removed} />
      {Special && !staged && <ToolHead tool={tool} standalone />}
      <ModeHandoff.Provider value={staged ? modeState : null}>
        {Special ? (
          <Suspense fallback={<div className="page-loading"><Spinner /></div>}>
            {staged ? <Special tool={tool} jobId={restoreJob} head={head} meta={<ToolMeta tool={tool} />} /> : <Special tool={tool} jobId={jobId} />}
          </Suspense>
        ) : (
          <GenericTool tool={tool} jobId={restoreJob} head={head} meta={<ToolMeta tool={tool} />} />
        )}
      </ModeHandoff.Provider>
      {Special && !staged && <ToolMeta tool={tool} />}
    </div>
  );
}

const EXEC_REQUIRES_LABEL: Record<string, string> = {
  ffmpeg: 'FFmpeg', ffprobe: 'FFprobe', imagemagick: 'ImageMagick', vips: 'libvips', exiftool: 'ExifTool', qpdf: 'qpdf',
  poppler: 'Poppler', ghostscript: 'Ghostscript', tesseract: 'Tesseract', whisper: 'whisper.cpp', piper: 'Piper',
  rembg: 'rembg', realesrgan: 'Real-ESRGAN', libreoffice: 'LibreOffice', pandoc: 'Pandoc', '7zip': '7-Zip', bwrap: 'Bubblewrap',
};

/** Title, pin and one-line purpose, at the top of the settings panel. */
function ToolHead({ tool, standalone, children }: { tool: ToolInfo; standalone?: boolean; children?: React.ReactNode }) {
  const favs = useStore(favStore);
  const fav = favs.includes(tool.id);
  return (
    <header className={cx('tool-head', standalone && 'is-standalone')}>
      <div className="tool-title-row">
        <h1 className="tool-title" tabIndex={-1} data-route-focus>{tool.name}</h1>
        <button
          type="button"
          className={cx('star-btn star-lg', fav && 'is-on')}
          aria-pressed={fav}
          aria-label={fav ? `Unpin ${tool.name}` : `Pin ${tool.name}`}
          title={fav ? 'Unpin' : 'Pin to the sidebar'}
          onClick={() => toggleFavorite(tool.id)}
        >
          <Pin size={15} aria-hidden fill={fav ? 'currentColor' : 'none'} />
        </button>
      </div>
      <p className="tool-desc">{tool.description}</p>
      {tool.dev && <DevNotice tool={tool} />}
      {children}
    </header>
  );
}

/** A dev-slot tool: untrusted and private to its author; an owner promotes it. */
function DevNotice({ tool }: { tool: ToolInfo }) {
  const { backend, isServer, isAdmin, me, reloadTools } = useApp();
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const canPromote = !!backend.promoteExtension && (!isServer || (isAdmin && (me?.user.via === 'session' || me?.user.via === 'none')));
  const promote = async () => {
    setBusy(true);
    try {
      const r = await backend.promoteExtension!(tool.id);
      // The notice unmounts once the tool reloads as trusted.
      if (r.passed) toast.success(`Promoted ${tool.id}`);
      else toast.error(r.error ?? `Promoted ${tool.id}, but a test failed`);
      await reloadTools();
    } catch (e) { setErr(errorText(e)); } finally { setBusy(false); }
  };
  return (
    <Callout
      tone="info"
      icon={FlaskConical}
      title="Dev tool"
      actions={canPromote && <Button size="sm" variant="secondary" onClick={promote} disabled={busy}>Promote</Button>}
    >
      Not trusted yet: only its author can see or run it, and it reloads when its manifest changes.
      {canPromote ? ' Promote it to trust it and share it.' : ' An owner promotes it to trusted.'}
      {err && <div className="small field-error">{err}</div>}
    </Callout>
  );
}

/** Where it runs and what it touches: kept, but quiet, under the run button. */
function ToolMeta({ tool }: { tool: ToolInfo }) {
  const { status, isServer, backend } = useApp();
  const items: { icon: typeof Server; text: string; title: string; warn?: boolean }[] = [
    isServer
      ? { icon: Server, text: `Runs on ${status.instance_name && status.instance_name !== 'Dogubako' ? status.instance_name : 'this server'}`, title: 'Your files are uploaded to and processed by this server' }
      : backend.mode === 'browser'
        ? { icon: Cpu, text: 'Runs in your browser', title: 'Inputs and outputs stay in this tab' }
        : { icon: Cpu, text: 'Runs on this device', title: 'Nothing leaves this computer' },
  ];
  if (tool.permissions.includes('network')) items.push({ icon: Globe, text: 'Uses network', title: 'This tool makes outbound network requests' });
  if (tool.execution === 'model') items.push({ icon: Brain, text: 'Local model', title: `Uses a locally installed ${tool.requires_model ?? ''} model` });
  if (tool.requires.length) items.push({ icon: Plug, text: tool.requires.map((r) => EXEC_REQUIRES_LABEL[r] ?? r).join(', '), title: 'External program used by this tool' });
  if (tool.destructive) {
    items.push(touchesFiles(tool)
      ? { icon: ShieldAlert, text: 'Modifies files', title: 'Can modify files outside this job', warn: true }
      : { icon: ShieldAlert, text: 'Real-world effect', title: `Acts outside Dogubako; runs only when you press ${tool.action ?? 'Run'}`, warn: true });
  }
  return (
    <footer className="tool-meta">
      {items.map(({ icon: I, text, title, warn }) => (
        <span key={text} className={cx('tool-meta-item', warn && 'is-warn')} title={title}><I size={12} aria-hidden />{text}</span>
      ))}
      <span className="tool-id mono" title="Tool id (CLI / API / MCP)">{tool.id}</span>
    </footer>
  );
}

function Availability({ tool, removed }: { tool: ToolInfo; removed?: boolean }) {
  const a = tool.availability;
  const { backend, isAdmin, isServer } = useApp();
  // Everything missing can be downloaded: GetMissing then says who to ask.
  const offersOnly = downloadOffers(a, backend).length === (a.missing?.length ?? 0) + (a.missing_model ? 1 : 0);
  const hints = useMemo(() => (a.missing ?? []).map((m) => ({ name: m.name, hint: m.hint })), [a.missing]);
  if (removed) {
    return <Callout tone="warn" icon={TriangleAlert} title="This tool was removed">A run already in progress finishes; new runs are off.</Callout>;
  }
  if (a.available) return null;
  if (!a.platform_supported) {
    return <Callout tone="warn" icon={TriangleAlert} title="Not available on this operating system">{a.reason}</Callout>;
  }
  if (a.unset_settings?.length && !hints.length && !a.missing_model) {
    return (
      <Callout
        tone="warn"
        icon={TriangleAlert}
        title={a.reason ?? `Set up ${tool.name} in Settings`}
        actions={(!isServer || isAdmin) && <a className="btn btn-secondary btn-sm" href={href.settings('extensions')}>Extensions</a>}
      >
        {isServer && !isAdmin ? 'Ask an administrator to set it up.' : `Needs: ${a.unset_settings.join(', ')}.`}
      </Callout>
    );
  }
  return (
    <Callout
      tone="warn"
      icon={Package}
      title={hints.length ? `Needs ${hints.map((h) => h.name).join(' and ')}` : 'Needs a model'}
      actions={(!isServer || isAdmin) && (
        <a className="btn btn-secondary btn-sm" href={href.settings(a.missing_model && !hints.length ? 'models' : 'dependencies')}>
          {a.missing_model && !hints.length ? 'Models' : 'Dependencies'}
        </a>
      )}
    >
      {hints.map((h) => (
        <div key={h.name} className="hint-line">
          <span>{h.hint}</span>
          <CopyButton text={h.hint} iconOnly label={`Copy install hint for ${h.name}`} />
        </div>
      ))}
      {a.missing_model && <div className="hint-line"><span>{a.missing_model}</span></div>}
      <GetMissing availability={a} />
      {isServer && !isAdmin && !offersOnly && <div className="muted small">Ask an administrator of this instance to install it.</div>}
    </Callout>
  );
}
