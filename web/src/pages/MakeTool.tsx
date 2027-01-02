import { useRef, useState } from 'react';
import { CircleAlert, CircleCheck, CircleDashed, Globe, Hammer, Lock, Plus, Settings2, ShieldAlert, Trash2, Wand2 } from 'lucide-react';
import { useApp, notifyToolsChanged } from '../lib/app';
import { href, navigate } from '../lib/router';
import { toast } from '../components/toast';
import { errorText } from '../lib/errors';
import { accessLines, makeTool, MAX_ROUNDS, type MakeResult, type MakeStage } from '../lib/assistant/maker';
import { targetFor } from '../lib/assistant/settings';
import { useAssistant } from '../lib/assistant/useAssistant';
import { ModelChip } from '../components/ModelPicker';
import { Button, Callout, PageHeader, Section, Spinner, cx } from '../components/ui';

const EXAMPLES = [
  'Show the weather where I live',
  'Look up a book by its ISBN and show the title, authors and year',
  'Tell me how many pages a PDF has',
];

function stageText(s: MakeStage): string {
  switch (s.kind) {
    case 'writing': return s.round === 1 ? 'Writing the tool…' : `Fixing it (try ${s.round} of ${MAX_ROUNDS})…`;
    case 'testing': return 'Installing it as a draft only you can see, and running its tests…';
    case 'fixing': return 'A test failed. Sending the error back…';
  }
}

/** "Describe a tool and get it": write, test, review what it can reach, add. */
export default function MakeToolPage({ initial = '' }: { initial?: string }) {
  const { backend } = useApp();
  const assistant = useAssistant();
  const [request, setRequest] = useState(initial);
  const [stages, setStages] = useState<MakeStage[]>([]);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<MakeResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [added, setAdded] = useState(false);
  const abort = useRef<AbortController | null>(null);
  const supported = !!backend.installDevManifest && backend.mode !== 'browser';
  const blocked = assistant.info && (!assistant.on || assistant.missing);

  const make = async () => {
    const q = request.trim();
    if (!q || busy) return;
    setBusy(true); setStages([]); setResult(null); setError(null); setAdded(false);
    const ctl = new AbortController();
    abort.current = ctl;
    try {
      const r = await makeTool({
        backend, target: targetFor(assistant.settings), model: assistant.model, request: q, signal: ctl.signal,
        onStage: (s) => setStages((xs) => [...xs, s]),
      });
      setResult(r);
      notifyToolsChanged();
    } catch (e) {
      if ((e as Error)?.name !== 'AbortError') setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const report = result && result.kind !== 'cannot' ? result.report : undefined;
  const add = async () => {
    if (!report || !backend.promoteExtension) return;
    try {
      const r = await backend.promoteExtension(report.id);
      setAdded(true);
      notifyToolsChanged();
      toast.success(`Added ${r.name || report.name} to your tools`);
    } catch (e) { toast.error(errorText(e)); }
  };
  const discard = async () => {
    if (!report || !backend.uninstallExtension) return;
    try {
      await backend.uninstallExtension(report.id);
      setResult(null); setStages([]);
      notifyToolsChanged();
      toast.success('Discarded the draft');
    } catch (e) { toast.error(errorText(e)); }
  };

  return (
    <div className="page make-page">
      <PageHeader icon={Wand2} title="Make a tool" subtitle="Describe what you want. Dogubako writes a small tool, tests it, and shows you exactly what it can reach before you add it." />
      {!supported && <Callout tone="info">Making tools needs the desktop app or a Dogubako server.</Callout>}
      {supported && blocked && (
        <Callout tone="info" title={assistant.on ? assistant.missing : 'Choose a model first'}
          actions={<Button size="sm" variant="primary" icon={Settings2} onClick={() => navigate(href.settings('assistant'))}>{assistant.on ? 'Finish setup' : 'Set up'}</Button>}>
          A model you pick in Plain words writes the tool. Nothing runs until you try it.
        </Callout>
      )}
      <Section>
        <form className="make-form" onSubmit={(e) => { e.preventDefault(); void make(); }}>
          <label className="sr-only" htmlFor="make-request">Describe the tool</label>
          <textarea id="make-request" className="textarea make-input" rows={3} value={request} maxLength={4000}
            placeholder="Make a tool that…" onChange={(e) => setRequest(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) { e.preventDefault(); void make(); } }} />
          <div className="make-form-row">
            <div className="make-examples">
              {EXAMPLES.map((x) => <button key={x} type="button" className="chip" onClick={() => setRequest(x)}>{x}</button>)}
            </div>
            <ModelChip />
            {busy
              ? <Button variant="ghost" onClick={() => abort.current?.abort()}>Stop</Button>
              : <Button variant="primary" icon={Hammer} type="submit" disabled={!supported || !!blocked || !request.trim()}>Make it</Button>}
          </div>
        </form>
      </Section>

      {(busy || stages.length > 0) && (
        <Section title="Progress">
          <ol className="make-stages">
            {stages.map((s, i) => {
              const last = i === stages.length - 1;
              const Icon = s.kind === 'fixing' ? CircleAlert : last && busy ? null : CircleCheck;
              return (
                <li key={i} className={cx('make-stage', `is-${s.kind}`)}>
                  <span aria-hidden>{Icon ? <Icon size={15} /> : <Spinner size={14} />}</span>
                  <span>{stageText(s)}{s.kind === 'fixing' && <span className="muted small make-problem">{s.problem}</span>}</span>
                </li>
              );
            })}
            {busy && !stages.length && <li className="make-stage"><Spinner size={14} /> Starting…</li>}
          </ol>
        </Section>
      )}

      {error && <Callout tone="danger" icon={CircleAlert} title="Couldn’t make it">{error}</Callout>}
      {result?.kind === 'cannot' && (
        <Callout tone="warn" icon={CircleDashed} title="One tool can’t do all of that yet">{result.reason}</Callout>
      )}
      {result?.kind === 'failed' && (
        <Callout tone="warn" icon={CircleAlert} title={`Still failing after ${MAX_ROUNDS} tries`}
          actions={report ? <Button size="sm" variant="ghost" icon={Trash2} onClick={discard}>Discard draft</Button> : undefined}>
          <span className="pre-wrap">{result.reason}</span>
        </Callout>
      )}

      {report && result?.kind === 'made' && (
        <Section title={report.name || report.id} description={added ? 'Added to your tools.' : 'A draft only you can see. Try it, then add it or throw it away.'}
          actions={added
            ? <Button variant="primary" onClick={() => navigate(href.tool(report.id))}>Open it</Button>
            : <>
              <Button variant="ghost" icon={Trash2} onClick={discard}>Discard</Button>
              <Button variant="secondary" onClick={() => navigate(href.tool(report.id))}>Try it</Button>
              <Button variant="primary" icon={Plus} onClick={add}>Add to my tools</Button>
            </>}>
          <div className="make-review">
            <div className="make-card">
              <h3 className="make-card-title"><Lock size={15} aria-hidden /> What it can reach</h3>
              <ul className="make-access">
                {accessLines(report).map((l) => (
                  <li key={l.text} className={cx('make-access-line', `is-${l.tone}`)}>
                    {l.tone === 'warn' ? <ShieldAlert size={14} aria-hidden /> : l.tone === 'ok' ? <CircleCheck size={14} aria-hidden /> : <Globe size={14} aria-hidden />}
                    <span>{l.text}</span>
                  </li>
                ))}
              </ul>
              <p className="muted small">Dogubako enforces this list, not the tool. A tool that runs a program runs only inside the sandbox, also after you add it.</p>
            </div>
            <div className="make-card">
              <h3 className="make-card-title"><CircleCheck size={15} aria-hidden /> Tests</h3>
              <ul className="make-tests">
                {report.tests.map((t) => (
                  <li key={t.name} className={cx('make-test', `is-${t.status}`)}>{t.status === 'passed' ? '✓' : t.status === 'failed' ? '✗' : '–'} {t.name}</li>
                ))}
              </ul>
              <p className="muted small">Run against recorded answers, so testing touched nothing. {result.rounds > 1 ? `Fixed itself in ${result.rounds} tries.` : 'Passed on the first try.'}</p>
              {!!report.unset_settings?.length && <p className="small">Needs setting up after you add it: {report.unset_settings.join(', ')} (Settings → Extensions).</p>}
            </div>
          </div>
          <details className="make-manifest">
            <summary>Show the tool’s recipe</summary>
            <pre className="mono">{result.manifest}</pre>
          </details>
        </Section>
      )}
    </div>
  );
}
