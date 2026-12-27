import { Fragment, useEffect, useRef, useState } from 'react';
import { useApp } from '../lib/app';
import { href } from '../lib/router';
import { LogoMark } from '../components/Logo';
import { cx } from '../components/ui';
import { Foot } from './Foot';
import { WAYS, api, cli, mcp, type Way } from './ways';

/* ---- Each tool shows its work: small figures of real tools. Two of them run as you type. ---- */

/** Plays a figure once when it scrolls into view. Without motion it shows the finished state. */
function useSeen<T extends Element>() {
  const ref = useRef<T>(null);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    if (!ref.current || typeof IntersectionObserver === 'undefined') { setSeen(true); return; }
    const o = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting)) { setSeen(true); o.disconnect(); } }, { threshold: 0.4 });
    o.observe(ref.current);
    return () => o.disconnect();
  }, []);
  return [ref, seen] as const;
}

const CUES = [
  ['00:00:00,400 --> 00:00:02,600', 'So, how did the move go?'],
  ['00:00:02,950 --> 00:00:05,900', 'Better than I expected. The studio was ready by Friday.'],
] as const;
/** Louder where someone speaks, quiet in the gap between the two lines. */
const WAVE = Array.from({ length: 64 }, (_, i) => (i < 3 || i === 26 || i === 27 || i > 60 ? 5 : Math.round(12 + 30 * Math.abs(Math.sin(i * 1.7) * Math.cos(i / 5.3)))));

function Transcribe() {
  const [ref, seen] = useSeen<HTMLDivElement>();
  let n = 0;
  return (
    <div className={cx('ab-tr', seen && 'is-seen')} ref={ref} aria-hidden>
      <div className="ab-wave">{WAVE.map((h, i) => <i key={i} style={{ height: h, animationDelay: `${i * 45}ms` }} />)}</div>
      <div className="ab-srt">{CUES.map(([t, line], c) => (
        <p key={t}><b>{c + 1}</b><b>{t}</b><span>{line.split(' ').map((w) => <i key={n} style={{ animationDelay: `${200 + n++ * 170}ms` }}>{w} </i>)}</span></p>
      ))}</div>
    </div>
  );
}

const Pages = ({ from, n, tone }: { from: number; n: number; tone?: boolean }) => <>{Array.from({ length: n }, (_, i) => <i key={i} className={cx(tone && 'is-b')}>{from + i}</i>)}</>;
function Merge() {
  return (
    <div className="ab-mg" aria-hidden>
      <div><span>cover.pdf</span><p><Pages from={1} n={1} /></p></div>
      <div><span>lease.pdf</span><p><Pages from={1} n={4} tone /></p></div>
      <div className="is-out"><span>merged.pdf</span><p><Pages from={1} n={1} /><Pages from={2} n={4} tone /></p></div>
    </div>
  );
}

function Video() {
  const [ref, seen] = useSeen<HTMLDivElement>();
  return (
    <div className={cx('ab-vc', seen && 'is-seen')} ref={ref} aria-hidden>
      <p><span>Before</span><b>182 MB</b></p><div className="ab-bar"><i style={{ width: '100%' }} /></div>
      <p><span>Target 25 MB</span><b>24.8 MB</b></p><div className="ab-bar is-to"><i style={{ width: '13.6%' }} /></div>
    </div>
  );
}

const JSON_START = '{"name":"dogubako","tools":["pdf","image"],"local":true}';
function Json() {
  const [text, setText] = useState(JSON_START);
  let out = ''; let bad = '';
  try { out = text.trim() ? JSON.stringify(JSON.parse(text), null, 2) : ''; } catch { bad = 'Not valid JSON yet'; }
  return (
    <div className="ab-live">
      <label><span>Type or paste JSON</span><textarea value={text} onChange={(e) => setText(e.target.value)} rows={3} spellCheck={false} autoComplete="off" autoCapitalize="off" /></label>
      <p className="ab-state" role="status">{bad || (out ? 'Valid' : 'Empty')}</p>
      <pre tabIndex={0} aria-label="Formatted JSON">{bad ? '' : out}</pre>
    </div>
  );
}

function Hash() {
  const [text, setText] = useState('dogubako');
  const [hex, setHex] = useState('');
  useEffect(() => {
    let live = true;
    const subtle = globalThis.crypto?.subtle;
    if (subtle) void subtle.digest('SHA-256', new TextEncoder().encode(text)).then((b) => { if (live) setHex(Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('')); }, () => {});
    return () => { live = false; };
  }, [text]);
  return (
    <div className="ab-live">
      <label><span>Type anything</span><input value={text} onChange={(e) => setText(e.target.value)} spellCheck={false} autoComplete="off" autoCapitalize="off" /></label>
      <p className="ab-state">SHA-256</p>
      <output className="ab-hex">{hex}</output>
    </div>
  );
}

const CSV = [['name', 'joined', 'city'], [' Ana ', '3/14/2026', 'N/A'], ['Ben', 'Apr 2, 2026', ' Oslo']];
const CLEAN = [['name', 'joined', 'city'], ['Ana', '2026-03-14', ''], ['Ben', '2026-04-02', 'Oslo']];
const Grid = ({ rows, label, was }: { rows: string[][]; label: string; was?: string[][] }) => (
  <div><span>{label}</span><table><tbody>{rows.map((r, i) => <tr key={i}>{r.map((v, j) => <td key={j} className={cx(!i && 'is-h', was && was[i][j] !== v && 'is-new')}>{v}</td>)}</tr>)}</tbody></table></div>
);
const Csv = () => <div className="ab-csv" aria-hidden><Grid rows={CSV} label="Before" /><Grid rows={CLEAN} label="After" was={CSV} /></div>;

const WORK: { id: string; name: string; text: string; fig: () => JSX.Element; wide?: boolean }[] = [
  { id: 'speech.transcribe', name: 'Transcribe audio or video', text: 'Speech becomes text or subtitles, timed to the recording.', fig: Transcribe, wide: true },
  { id: 'dev.json', name: 'Format JSON', text: 'This one is running. Edit the text and see.', fig: Json },
  { id: 'files.hash', name: 'Hash and verify', text: 'So is this one. Checksums for text or files.', fig: Hash },
  { id: 'pdf.merge', name: 'Merge PDFs', text: 'Pages in the order you choose, counted before you save.', fig: Merge },
  { id: 'video.compress', name: 'Compress video', text: 'Pick the size you need and it aims for that.', fig: Video },
  { id: 'data.clean', name: 'Clean CSV data', text: 'Stray spaces, blanks and mixed dates put right.', fig: Csv, wide: true },
];

/* ---- One tool, four ways in: every view is generated from one description, as the real ones are. ---- */
function AppForm({ tool }: { tool: Way }) {
  return (
    <div className="ab-form">
      {tool.params.map((p) => (
        <p key={p.k}><span>{p.label}</span><b>{p.kind === 'bool' ? 'On' : p.kind === 'list' ? p.v.join(', ').toUpperCase() : p.kind === 'files' ? p.v.join(', ') : p.kind === 'choice' ? p.show : String(p.v)}</b></p>
      ))}
      <em>Run</em>
    </div>
  );
}

function Ways() {
  const [id, setId] = useState('image.compress');
  const tool = WAYS[id];
  return (
    <>
      <div className="ab-pick" role="group" aria-label="Pick a tool to compare">
        {Object.entries(WAYS).map(([k, t]) => <button key={k} type="button" aria-pressed={k === id} onClick={() => setId(k)}>{t.name}</button>)}
      </div>
      <div className="ab-ways">
        <section aria-label="App"><h3>App</h3><AppForm tool={tool} /></section>
        <section aria-label="Command line"><h3>Command line<a href="#/docs/cli/overview">Guide</a></h3><pre tabIndex={0}>{cli(id, tool).split(' ').map((w, i) => <Fragment key={i}>{i ? ' ' : ''}<span>{w}</span></Fragment>)}</pre></section>
        <section aria-label="HTTP API"><h3>HTTP API<a href="#/docs/reference/http-api">Reference</a></h3><pre tabIndex={0}>{api(id, tool)}</pre></section>
        <section aria-label="MCP, for agents"><h3>MCP, for agents<a href="#/mcp">Set up</a></h3><pre tabIndex={0}>{mcp(id, tool)}</pre></section>
      </div>
    </>
  );
}

/** What Dogubako is and why, for anyone who wants more than the tools on the front page. */
export function About() {
  const { toolMap } = useApp();
  return (
    <div className="pg ab">
      <header className="ab-hero">
        <h1 tabIndex={-1} data-route-focus>The file tools you keep googling, in one app.</h1>
        <p>Compress a photo, merge PDFs, transcribe an interview, format JSON. Dogubako does the small jobs you’d otherwise hand to a website you don’t know, and it does them on your own device.</p>
        <p className="ab-acts"><a className="pl-btn is-main" href="#/">Open the tools</a><a className="pl-btn" href="#/download">Download the app</a></p>
      </header>

      <section className="ab-sec" aria-labelledby="ab-work">
        <h2 id="ab-work">Each tool shows its work.</h2>
        <p className="ab-lede">Every tool gets a screen that fits the job: a transcript timed to the sound, pages you can count, a size you can aim for.</p>
        <div className="ab-grid">
          {WORK.map(({ id, name, text, fig: Fig, wide }) => (
            <article key={id} className={cx(wide && 'is-wide')}>
              <div className="ab-fig"><Fig /></div>
              <h3>{name}</h3>
              <p>{text} {toolMap.has(id) ? <a href={href.tool(id)} aria-label={`Open the tool: ${name}`}>Open the tool</a> : <a href="#/download">In the desktop app</a>}</p>
            </article>
          ))}
        </div>
      </section>

      <section className="ab-sec" aria-labelledby="ab-ways">
        <h2 id="ab-ways">One tool, four ways in.</h2>
        <p className="ab-lede">Each tool is described once. The app’s form, the command, the HTTP call and the MCP call are generated from that description and run by the same engine, so they always agree.</p>
        <Ways />
      </section>

      <section className="ab-sec" aria-labelledby="ab-files">
        <h2 id="ab-files">Your files go where Dogubako runs, and nowhere else.</h2>
        <p className="ab-lede">No account, no uploads to us and no telemetry.</p>
        <dl className="pg-qa">
          <div><dt>In your browser</dt><dd>Files are opened by the page and stay in the tab. Nothing is sent to a server.</dd></div>
          <div><dt>In the desktop app</dt><dd>Files are processed on your computer, by engines that run on it.</dd></div>
          <div><dt>On your own server</dt><dd>Files go to your server and stay there. You decide who gets an account.</dd></div>
        </dl>
        <p className="ab-fine">In the installed app, the Network and Web tools go online because that is their job, and optional extras such as speech recognition download only when you ask for them.</p>
      </section>

      <section className="ab-sec" aria-labelledby="ab-more">
        <h2 id="ab-more">Self-hosting and agents</h2>
        <div className="ab-two">
          <div>
            <h3>Run it on your own server</h3>
            <p>Build it with Docker Compose on any Linux machine. It works on phones, and everyone gets an account of their own.</p>
            <pre tabIndex={0}>docker compose up -d --build</pre>
            <p><a href="#/docs/self-hosting/overview">Self-hosting guide</a></p>
          </div>
          <div>
            <h3>Give your agents the same tools</h3>
            <p>MCP, an HTTP API and a command line, with one token per agent that only opens the tools you list.</p>
            <ul className="ab-pol" aria-label="An agent allowed to use video and speech tools">
              {([['video.compress', true], ['speech.transcribe', true], ['pdf.merge', false]] as const).map(([t, ok]) => <li key={t}><code>{t}</code><span>{ok ? 'Allowed' : 'Denied'}</span></li>)}
            </ul>
            <p><a href="#/docs/agents/overview">Agents guide</a></p>
          </div>
        </div>
      </section>

      <section className="ab-name" aria-label="The name">
        <LogoMark size={44} />
        <p><b lang="ja">道具箱</b><span><i>dōgu-bako</i>, Japanese for “toolbox”.</span></p>
      </section>
      <Foot />
    </div>
  );
}
