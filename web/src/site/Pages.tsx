import { useEffect, useState } from 'react';
import { Check, Copy } from 'lucide-react';
import { useApp } from '../lib/app';
import { favorites, useStore } from '../lib/store';
import { formatBytes, plural } from '../lib/format';
import { href } from '../lib/router';
import { Foot } from './Foot';

const RELEASE = 'https://github.com/Mischa-dev/Dogubako/releases/tag/v0.1.0-alpha.4';

function Head({ title, children }: { title: string; children: React.ReactNode }) {
  return <header className="pg-head"><h1 tabIndex={-1} data-route-focus>{title}</h1><p>{children}</p></header>;
}

/* ---- pricing ---- */
const FREE: [string, string, string, string][] = [
  ['In your browser', 'Every tool on this site, with no account', '#/', 'Open'],
  ['On your computer', 'The desktop app and the command line', '#/download', 'Download'],
  ['On your own server', 'For your household or team, with Docker', '#/docs/self-hosting/overview', 'Set up'],
  ['From your AI', 'The MCP server, on your computer or your server', '#/mcp', 'Set up'],
];
export function Pricing() {
  return (
    <div className="pg is-narrow">
      <Head title="Pricing">Dogubako is free. The tools run on your device or your server, with no ads and no watermarks.</Head>
      <ul className="pg-list">
        {FREE.map(([n, d, to, say]) => <li key={n}><span><b>{n}</b><i>{d}</i></span><a className="pl-btn" href={to} aria-label={`${say}: ${n}`}>{say}</a></li>)}
      </ul>
      <p className="pg-after"><a href="#/docs/project/licensing">Open source under the AGPL-3.0</a></p>
      <Foot />
    </div>
  );
}

/* ---- MCP ---- */
function Code({ text }: { text: string }) {
  const [done, setDone] = useState(false);
  return (
    <div className="pg-code"><pre><code>{text}</code></pre>
      <button type="button" aria-label={done ? 'Copied' : 'Copy'} onClick={() => { void navigator.clipboard?.writeText(text).then(() => { setDone(true); window.setTimeout(() => setDone(false), 1600); }, () => {}); }}>{done ? <Check size={15} aria-hidden /> : <Copy size={15} aria-hidden />}</button>
    </div>
  );
}
const JSON_LOCAL = `{
  "mcpServers": {
    "dogubako": {
      "command": "dogubako",
      "args": ["mcp", "serve", "--discovery", "compact"]
    }
  }
}`;
export function Mcp() {
  return (
    <div className="pg is-narrow">
      <Head title="Use Dogubako from your AI">Dogubako is an MCP server. Claude, or any other MCP client, can find its tools and run them on your files.</Head>
      <section className="pg-step">
        <h2>On your computer</h2>
        <p>Free. The tools run on your machine, so your files stay there. You need the <a href="#/docs/start/install?at=cli">command line version</a>.</p>
        <h3>Claude Code</h3>
        <Code text="claude mcp add dogubako -- dogubako mcp serve --discovery compact" />
        <h3>Claude Desktop and other clients</h3>
        <Code text={JSON_LOCAL} />
        <p><a href="#/docs/agents/local">Choose which tools and folders it may use</a></p>
      </section>
      <section className="pg-step">
        <h2>On your own server</h2>
        <p>Free. Your agents share one server, and each gets its own token that opens only the tools you allow.</p>
        <Code text={'claude mcp add --transport http dogubako https://your-server/mcp \\\n  --header "Authorization: Bearer dgb_…"'} />
        <p><a href="#/docs/agents/remote">Set up a remote agent</a></p>
      </section>
      <Foot />
    </div>
  );
}

/* ---- download ---- */
const BUILDS: [string, string, string | null][] = [
  ['macOS', 'macOS 15 or newer, Apple silicon', RELEASE],
  ['Linux', 'Debian 12, Ubuntu 22.04 or newer, x86-64', RELEASE],
  ['Command line', 'macOS, Linux and Windows', RELEASE],
  ['Server', 'Docker, on any Linux machine', '#/docs/self-hosting/docker'],
  ['Windows app', 'Comes after the alpha', null],
];
export function Download() {
  return (
    <div className="pg is-narrow">
      <Head title="Download">The desktop app adds the tools a browser can’t run, handles bigger files, and works offline. It’s an alpha, version 0.1.0-alpha.4.</Head>
      <ul className="pg-list">
        {BUILDS.map(([n, d, to]) => (
          <li key={n}><span><b>{n}</b><i>{d}</i></span>
            {to ? <a className="pl-btn" href={to} {...(to.startsWith('http') ? { target: '_blank', rel: 'noopener' } : {})} aria-label={`${to.startsWith('http') ? 'Download' : 'Set up'}: ${n}`}>{to.startsWith('http') ? 'Download' : 'Set up'}</a> : null}</li>
        ))}
      </ul>
      <p className="pg-after"><a href="#/docs/start/install">Installation guide</a><a href="#/docs/start/alpha">What to expect from the alpha</a></p>
      <Foot />
    </div>
  );
}

/* ---- account: what this browser holds ---- */
export function Account() {
  const { backend } = useApp();
  const pins = useStore(favorites);
  const [files, setFiles] = useState<{ n: number; size: number } | null>(null);
  const [runs, setRuns] = useState<number | null>(null);
  useEffect(() => {
    let live = true;
    backend.listFiles?.().then((r) => { if (live) setFiles({ n: r.files.length, size: r.files.reduce((k, f) => k + (f.size || 0), 0) }); }, () => {});
    backend.listJobs(200).then((j) => { if (live) setRuns(j.length); }, () => {});
    return () => { live = false; };
  }, [backend]);
  const here: [string, string, string, string][] = [
    ['Files', files ? (files.n ? `${plural(files.n, 'file')}, ${formatBytes(files.size)}` : 'None in this tab') : '', href.files, 'Open'],
    ['History', runs === null ? '' : runs ? plural(runs, 'run') : 'Nothing yet', href.history, 'Open'],
    ['Pinned tools', pins.length ? plural(pins.length, 'tool') : 'None', href.favorites, 'Open'],
    ['Settings', 'Theme, defaults and tools', href.settings(), 'Open'],
  ];
  return (
    <div className="pg is-narrow">
      <Head title="Account">You don’t need an account. Every tool here works signed out, and your work stays in this browser.</Head>
      <h2 className="pg-h2">In this browser</h2>
      <ul className="pg-list">{here.map(([n, d, to, say]) => <li key={n}><span><b>{n}</b><i>{d}</i></span><a className="pl-btn" href={to} aria-label={`${say} ${n}`}>{say}</a></li>)}</ul>
      <p className="pg-after">Dogubako has no sign-in here. Accounts exist on a server you run yourself. <a href="#/docs/self-hosting/overview">Self-hosting guide</a></p>
      <Foot />
    </div>
  );
}
