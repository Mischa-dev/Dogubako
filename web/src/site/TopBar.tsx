import { useEffect, useRef, useState } from 'react';
import { Menu as MenuIcon, Moon, Search, Sun, UserRound, X } from 'lucide-react';
import { LogoMark } from '../components/Logo';
import { Kbd, cx, modKey } from '../components/ui';
import { href, useRoute } from '../lib/router';
import { cycleTheme, prefs, resolvedTheme, useStore } from '../lib/store';

const LINKS = [['Tools', '#/', ''], ['Docs', '#/docs', 'docs'], ['MCP', '#/mcp', 'mcp'], ['Pricing', '#/pricing', 'pricing'], ['Download', '#/download', 'download'], ['About', '#/about', 'about']] as const;
const SITE = ['docs', 'mcp', 'pricing', 'download', 'about', 'account', 'passport-photo'];

/** The one bar on every screen: the tools first, everything else one click away. */
export function TopBar({ onSearch }: { onSearch: () => void }) {
  const route = useRoute();
  useStore(prefs);
  const dark = resolvedTheme() === 'dark';
  const [open, setOpen] = useState(false);
  const bar = useRef<HTMLElement>(null);
  const p0 = route.parts[0] ?? '';
  const at = SITE.includes(p0) ? p0 : '';
  useEffect(() => { setOpen(false); }, [route.path]);
  useEffect(() => {
    if (!open) return;
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    const down = (e: MouseEvent) => { if (!bar.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener('keydown', key); document.addEventListener('mousedown', down);
    return () => { document.removeEventListener('keydown', key); document.removeEventListener('mousedown', down); };
  }, [open]);
  return (
    <header className={cx('tp', open && 'is-open')} ref={bar}>
      <a href="#/" className="tp-brand" aria-label="Dogubako, all tools"><LogoMark size={22} /><span>Dogubako</span></a>
      <nav className="tp-links" id="tp-links" aria-label="Main">
        {LINKS.map(([label, to, k]) => <a key={k} href={to} aria-current={at === k ? 'page' : undefined}>{label}</a>)}
        <span className="tp-phone">
          <a href={href.files}>Files</a><a href={href.history}>History</a><a href={href.settings()}>Settings</a><a href="#/account">Account</a>
        </span>
      </nav>
      <div className="tp-acts">
        {p0 && <button type="button" className="tp-search" onClick={onSearch} aria-label="Search tools"><Search size={15} aria-hidden /><span>Search tools</span><Kbd>{modKey} K</Kbd></button>}
        <button type="button" className="tp-icon" onClick={cycleTheme} aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}>{dark ? <Sun size={17} aria-hidden /> : <Moon size={17} aria-hidden />}</button>
        <a className="tp-icon tp-wide" href="#/account" aria-label="Account" title="Account" aria-current={at === 'account' ? 'page' : undefined}><UserRound size={17} aria-hidden /></a>
        <button type="button" className="tp-icon tp-menu" aria-expanded={open} aria-controls="tp-links" aria-label={open ? 'Close menu' : 'Menu'} onClick={() => setOpen((o) => !o)}>{open ? <X size={19} aria-hidden /> : <MenuIcon size={19} aria-hidden />}</button>
      </div>
    </header>
  );
}
