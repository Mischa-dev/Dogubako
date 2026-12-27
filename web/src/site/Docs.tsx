import { useEffect, useMemo, useRef, useState } from 'react';
import { Search } from 'lucide-react';
import { useRoute } from '../lib/router';
import { cx } from '../components/ui';
import nav from './docs-nav.json';
import { Foot } from './Foot';

interface Page { title: string; desc: string; html: string; toc: [string, string][] }
const NAV = nav as unknown as [string, [string, string][]][];
const FLAT = NAV.flatMap(([, items]) => items);
export const DOC_SLUGS = new Set(FLAT.map(([s]) => s));
const FIRST = 'start/introduction';

/** The documentation, in the same window as the tools. */
export function Docs({ slug = FIRST }: { slug?: string }) {
  const route = useRoute();
  const at = route.query.get('at');
  const [page, setPage] = useState<Page | null>(null);
  const [bad, setBad] = useState(false);
  const [q, setQ] = useState('');
  const [open, setOpen] = useState(false);
  const body = useRef<HTMLElement>(null);
  useEffect(() => {
    let live = true;
    setBad(false); setOpen(false);
    import('./docs-pages.json').then((m) => { if (live) setPage((m.default as unknown as Record<string, Page>)[slug]); }, () => { if (live) setBad(true); });
    return () => { live = false; };
  }, [slug]);
  const jump = (id: string) => body.current?.querySelector(`[id="${CSS.escape(id)}"]`)?.scrollIntoView?.({ block: 'start' });
  useEffect(() => { if (page && at) jump(at); }, [page, at]);
  const i = FLAT.findIndex(([s]) => s === slug);
  const word = q.trim().toLowerCase();
  const shown = useMemo(() => NAV.map(([g, items]) => [g, word ? items.filter(([, t]) => t.toLowerCase().includes(word) || g.toLowerCase().includes(word)) : items] as const).filter(([, items]) => items.length), [word]);
  return (
    <div className="dc">
      <button type="button" className="dc-toggle" aria-expanded={open} aria-controls="dc-nav" onClick={() => setOpen((o) => !o)}>{open ? 'Close contents' : 'Contents'}</button>
      <nav className={cx('dc-nav', open && 'is-open')} id="dc-nav" aria-label="Documentation">
        <label className="dc-find"><Search size={14} aria-hidden /><input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter pages" aria-label="Filter pages" autoComplete="off" /></label>
        {shown.map(([g, items]) => (
          <div key={g}><h2>{g}</h2><ul>{items.map(([s, t]) => <li key={s}><a href={`#/docs/${s}`} aria-current={s === slug ? 'page' : undefined}>{t}</a></li>)}</ul></div>
        ))}
        {!shown.length && <p className="dc-none">No page has that in its title.</p>}
      </nav>
      <article className="dc-body" ref={body} aria-busy={!page && !bad}
        onClick={(e) => { const a = (e.target as HTMLElement).closest?.('a[data-at]'); if (a) { e.preventDefault(); jump(a.getAttribute('data-at')!); } }}>
        {bad ? <><h1 tabIndex={-1} data-route-focus>This page didn’t load</h1><p>Read it in the <a href={`https://docs.dogubako.app/${slug}/`} target="_blank" rel="noopener">online documentation</a>.</p></>
          : page && <>
            <h1 tabIndex={-1} data-route-focus>{page.title}</h1>
            <p className="dc-lead">{page.desc}</p>
            <div className="dc-text" dangerouslySetInnerHTML={{ __html: page.html }} />
            <p className="dc-next">
              {i > 0 && <a href={`#/docs/${FLAT[i - 1][0]}`}><span>Previous</span>{FLAT[i - 1][1]}</a>}
              {i < FLAT.length - 1 && <a className="is-next" href={`#/docs/${FLAT[i + 1][0]}`}><span>Next</span>{FLAT[i + 1][1]}</a>}
            </p>
            <Foot />
          </>}
      </article>
      <aside className="dc-toc" aria-label="On this page">
        {!!page?.toc.length && <><h2>On this page</h2><ul>{page.toc.map(([t, id]) => <li key={id}><a href={`#/docs/${slug}?at=${id}`} data-at={id} onClick={(e) => { e.preventDefault(); jump(id); }}>{t}</a></li>)}</ul></>}
      </aside>
    </div>
  );
}
