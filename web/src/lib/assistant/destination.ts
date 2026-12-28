import { providerById, type ProviderId } from './providers';
import { providerConfig, type AssistantSettings } from './settings';

/**
 * Where model requests really go. It is read from the address that is sent to
 * the relay, never from which preset was picked: every preset's address can be
 * edited, and on a server "localhost" is the server, not the person's computer.
 */
export type DestinationKind =
  /** A program on this computer (desktop app, loopback address). */
  | 'device'
  /** A program on the computer the Dogubako server runs on (loopback address). */
  | 'server-host'
  /** Any other computer, on the local network or elsewhere. */
  | 'other'
  /** The administrator's endpoint. Its address is not sent to browsers. */
  | 'admin'
  /** No address yet, or one the relay refuses. Nothing can be sent. */
  | 'none';

export interface Destination {
  kind: DestinationKind;
  /** Host and port only: never credentials, path, query or fragment. */
  host: string | null;
  /** Short name for menus and rows: "OpenAI", "Ollama at 192.168.1.20:11434". */
  short: string;
  /** What is sent and where, in full sentences. */
  disclosure: string;
}

/** The address as the relay reads it, or null when it would refuse it (see `normalize_base_url` in crates/core/src/llm.rs). */
function relayUrl(raw: string): URL | null {
  let u: URL;
  try { u = new URL(raw.trim()); } catch { return null; }
  if (u.protocol !== 'https:' && u.protocol !== 'http:') return null;
  if (!u.hostname || u.username || u.password || /[?#]/.test(u.href)) return null;
  return u;
}

/** Whether a host (as `URL` normalizes it) is the computer the request starts from. */
function isLoopback(hostname: string): boolean {
  const h = hostname.toLowerCase().replace(/\.$/, '');
  return h === 'localhost' || h.endsWith('.localhost')
    || /^127\.\d+\.\d+\.\d+$/.test(h) || h === '0.0.0.0'
    || h === '[::1]' || h === '[::]' || /^\[::ffff:7f[0-9a-f]{2}:/.test(h);
}

/** `onServer`: the relay runs on a Dogubako server, not in the desktop app. */
export function destinationOf(s: AssistantSettings, onServer: boolean, id: ProviderId = s.provider): Destination {
  const preset = providerById(id);
  const files = `The files themselves are processed ${onServer ? 'by the Dogubako server' : 'on this device'} and are not uploaded to the model.`;
  const sent = (where: string) => `Your request, file names and tool results, which can include text taken from your files, go to ${where}`;

  if (id === 'server') {
    return {
      kind: 'admin', host: null, short: 'this server’s model',
      disclosure: `${sent('the model this server’s administrator chose')}. It may run on another computer or at an outside company; ask the administrator which. ${files}`,
    };
  }

  const raw = providerConfig(s, id).baseUrl;
  const url = relayUrl(raw);
  if (!url) {
    return {
      kind: 'none', host: null, short: `${preset.name}, no usable address`,
      disclosure: raw.trim()
        ? 'This base URL can’t be used, so nothing is sent. It has to start with http:// or https:// and hold no user name, password, “?” or “#”.'
        : 'There is no base URL yet, so nothing is sent.',
    };
  }

  const host = url.host;
  if (isLoopback(url.hostname)) {
    const onward = 'If that program passes requests on, for example to a cloud model, they leave with it.';
    return onServer
      ? { kind: 'server-host', host, short: `${preset.name} on the server`, disclosure: `${sent(`a program on the Dogubako server (${host}), not on your own computer`)}. ${onward} ${files}` }
      : { kind: 'device', host, short: `${preset.name} on this device`, disclosure: `${sent(`a program on this device (${host})`)}. ${onward} ${files}` };
  }
  // A preset's name vouches for its own address only.
  const own = !!preset.baseUrl && relayUrl(preset.baseUrl)?.host === host;
  return {
    kind: 'other', host,
    short: own ? preset.name : `${preset.name} at ${host}`,
    disclosure: `${sent(own ? `${preset.name} (${host})` : `another computer, ${host}`)}. ${files}`,
  };
}
