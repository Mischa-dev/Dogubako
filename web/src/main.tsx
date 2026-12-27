import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { initTheme } from './lib/store';
import { App } from './App';
import '@fontsource-variable/instrument-sans/index.css';
import '@fontsource/dm-mono/400.css';
import '@fontsource/dm-mono/500.css';
import './styles/tokens.css';
import './styles/base.css';
import './styles/components.css';
import './styles/layout.css';
import './styles/tool.css';
import './styles/toolpage.css';
import './styles/home.css';
import './styles/intent.css';
import './styles/assistant.css';
import './site/site.css';

initTheme();
// The public site has its own plainer look. `?mode=server` opens a server's app, which keeps the usual one.
if (import.meta.env.MODE === 'browser' && new URLSearchParams(location.search).get('mode') !== 'server') document.documentElement.classList.add('is-site');

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
