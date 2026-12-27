import { useMemo, useState } from 'react';
import { Folder, History, Pin, Search, Settings, X } from 'lucide-react';
import { useApp } from '../lib/app';
import { href, navigate } from '../lib/router';
import { search } from '../lib/search';
import { pickAndOpen } from '../components/DropOverlay';
import type { ToolInfo } from '../lib/types';
import { Foot } from './Foot';

/** The jobs people search for most, shown before the full list. */
const COMMON = ['image.compress', 'image.convert', 'pdf.merge', 'pdf.compress', 'pdf.split', 'video.compress', 'video.trim', 'dev.json'];

/** What a tool does, in a few words: its first sentence, without the asides. */
const says = (t: ToolInfo) => {
  const s = t.description.replace(/\s*\([^)]*\)/g, '').split(/(?<=\w{3})\.\s|;\s|\s[—–]\s/)[0].replace(/\.$/, '');
  const short = s.split(/:\s/)[0];
  return short.length > 11 ? short : s;
};

function Rows({ tools }: { tools: ToolInfo[] }) {
  return (
    <ul className="st-rows">
      {tools.map((t) => <li key={t.id}><a href={href.tool(t.id)}><b>{t.name}</b><span>{says(t)}</span></a></li>)}
    </ul>
  );
}

/** The front page is the app: open files, or pick a tool. Nothing to read first. */
export function Start() {
  const { visibleTools, categories, docs, toolMap } = useApp();
  const [q, setQ] = useState('');
  const [cat, setCat] = useState('');
  const word = q.trim();
  const hits = useMemo(() => (word ? search(docs, word, { limit: 60 }).map((r) => r.item).filter((t) => !cat || t.category === cat) : []), [docs, word, cat]);
  const groups = useMemo(() => categories.filter((c) => !cat || c.id === cat)
    .map((c) => ({ c, tools: visibleTools.filter((t) => t.category === c.id) })).filter((g) => g.tools.length), [categories, visibleTools, cat]);
  const common = COMMON.map((id) => toolMap.get(id)).filter((t): t is NonNullable<typeof t> => !!t);
  return (
    <div className="st">
      <section className="st-open" aria-labelledby="st-h">
        <div className="st-open-text">
          <h1 id="st-h" tabIndex={-1} data-route-focus>File tools that run on your device</h1>
          <p>Convert, compress and edit images, video, audio, PDFs and data. Free, with no account and no uploads.</p>
        </div>
        <div className="st-drop">
          <button type="button" className="pl-btn is-main" onClick={() => void pickAndOpen()}>Open files</button>
          <p>or drop them anywhere on this page</p>
        </div>
      </section>
      <div className="st-body">
        <nav className="st-rail" aria-label="Tool categories">
          <button type="button" aria-pressed={!cat} onClick={() => setCat('')}>All tools<i>{visibleTools.length}</i></button>
          {categories.map((c) => <button key={c.id} type="button" aria-pressed={cat === c.id} onClick={() => setCat(c.id)}>{c.label}<i>{c.count}</i></button>)}
          <span className="st-rail-own">
            <a href={href.files}><Folder size={15} aria-hidden />Files</a>
            <a href={href.history}><History size={15} aria-hidden />History</a>
            <a href={href.favorites}><Pin size={15} aria-hidden />Pinned</a>
            <a href={href.settings()}><Settings size={15} aria-hidden />Settings</a>
          </span>
        </nav>
        <div className="st-list">
          <div className="st-find">
            <Search size={16} aria-hidden />
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Find a tool" aria-label="Find a tool" autoComplete="off" spellCheck={false}
              onKeyDown={(e) => { if (e.key === 'Enter' && hits[0]) navigate(href.tool(hits[0].id)); if (e.key === 'Escape') setQ(''); }} />
            {q && <button type="button" onClick={() => setQ('')} aria-label="Clear"><X size={15} aria-hidden /></button>}
          </div>
          {word ? (
            <section aria-label="Matching tools">
              <h2>{hits.length ? `${hits.length} ${hits.length === 1 ? 'match' : 'matches'}` : 'No matches'}</h2>
              {hits.length ? <Rows tools={hits} /> : <p className="st-none">Nothing matches “{word}”. Try a file type such as PDF, or a word such as “smaller”.</p>}
            </section>
          ) : <>
            {!cat && <section aria-labelledby="st-common"><h2 id="st-common">Most used</h2><Rows tools={common} /></section>}
            {groups.map(({ c, tools }) => <section key={c.id} aria-labelledby={`st-${c.id}`}><h2 id={`st-${c.id}`}>{c.label}</h2><Rows tools={tools} /></section>)}
          </>}
        </div>
      </div>
      <Foot />
    </div>
  );
}
