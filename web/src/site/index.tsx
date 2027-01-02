import { useRoute } from '../lib/router';
import { NotFound } from '../pages/NotFound';
import { About } from './About';
import { DOC_SLUGS, Docs } from './Docs';
import { Account, Download, Mcp, Pricing } from './Pages';
import { PassportPhoto } from './PassportPhoto';
import { Start } from './Start';

export { TopBar } from './TopBar';

/** The screens only the public site has. The tools themselves are the app's own pages. */
export function SitePage() {
  const { parts } = useRoute();
  switch (parts[0]) {
    case undefined: return <Start />;
    case 'about': return <About />;
    case 'docs': { const slug = parts.slice(1).join('/'); return !slug || DOC_SLUGS.has(slug) ? <Docs slug={slug || undefined} /> : <NotFound />; }
    case 'mcp': return <Mcp />;
    case 'pricing': return <Pricing />;
    case 'download': return <Download />;
    case 'account': return <Account />;
    case 'passport-photo': return <PassportPhoto />;
    default: return <NotFound />;
  }
}
