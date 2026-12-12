// The entry stays tiny so no other chunk imports it. WebKit evaluates a module
// worker's entry a second time when a lazily loaded chunk imports it, which
// duplicated the WASI classes and broke every engine bridge in Safari.
import type { WorkerReply, WorkerRequest } from './protocol';

const queued: WorkerRequest[] = [];
self.onmessage = ({ data }: MessageEvent<WorkerRequest>) => { queued.push(data); };
import('./workerMain').then(({ handle }) => {
  self.onmessage = ({ data }: MessageEvent<WorkerRequest>) => { void handle(data); };
  for (const data of queued.splice(0)) void handle(data);
}, (err: unknown) => {
  const fail = () => self.postMessage({ kind: 'error', error: {
    code: 'failed', message: 'Could not load the browser tools. Check the connection and reload. (' + String(err) + ')',
  } } satisfies WorkerReply);
  self.onmessage = fail;
  queued.splice(0).forEach(fail);
});
