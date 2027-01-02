import { describe, expect, it } from 'vitest';
import { currentToolId, keptId, migrateParams, migrateToolIds, retiredTool, taskEntries } from '../lib/toolAliases';
import { makeDoc, search } from '../lib/search';
import { holds, effectiveParam } from '../lib/schema';
import type { ParamSpec } from '../lib/types';
import catalog from '../../../site/public/tools.json';

describe('retired tool ids', () => {
  it('open the replacement set up as the old tool was', () => {
    expect(retiredTool('system.cpu')).toEqual({ id: 'system.overview', preset: { section: 'cpu' }, rename: {} });
    expect(retiredTool('files.archive_list')?.preset).toEqual({ list_only: true });
    expect(retiredTool('image.resize')).toBeUndefined();
    expect(retiredTool('constructor')).toBeUndefined();
  });

  it('map favorites and recents to current ids without duplicates', () => {
    expect(currentToolId('dev.hash')).toBe('files.hash');
    expect(migrateToolIds(['dev.hash', 'files.hash', 'image.resize'])).toEqual(['files.hash', 'image.resize']);
  });

  it('reopen saved runs with renamed options', () => {
    expect(migrateParams('text.regex_replace', { text: 'a1', pattern: '\\d', replacement: 'X' }))
      .toEqual({ regex: true, text: 'a1', find: '\\d', replace: 'X' });
    expect(migrateParams('image.resize', { width: 5 })).toEqual({ width: 5 });
    expect(migrateParams('text.word_frequency', { top: 0 })).toMatchObject({ top: 1_000_000 });
    expect(migrateParams('image.thumbnail', { size: 512, square: true })).toMatchObject({ width: 512, height: 512, fit: 'cover' });
    expect(migrateParams('image.thumbnail', { square: 'no' })).toMatchObject({ fit: 'contain' });
    expect(migrateParams('image.thumbnail', { square: 'Yes' })).toMatchObject({ fit: 'cover' });
    expect(migrateParams('dev.hash', { file: '/a.txt', text: 'x', algorithms: ['sha3_256'], encoding: 'HEX' }))
      .toEqual({ input: ['/a.txt'], algorithms: ['sha3-256'], encoding: 'hex', uppercase: true });
    expect(migrateParams('dev.hash', { file: '', text: 'x', algorithms: 'md5,sha3_512' }))
      .toEqual({ text: 'x', algorithms: 'md5,sha3-512' });
  });

  it('keep pins and recents of merged tasks on their task', () => {
    expect(keptId('pdf.unlock')).toBe('pdf.unlock');
    expect(keptId('dev.hash')).toBe('files.hash');
    expect(migrateToolIds(['pdf.unlock', 'pdf.protect', 'dev.hash'])).toEqual(['pdf.unlock', 'pdf.protect', 'files.hash']);
    expect(retiredTool('pdf.unlock')).toMatchObject({ id: 'pdf.protect', preset: { task: 'remove' }, name: 'Remove PDF Password' });
  });

  it('find a merged task by its old name, first', () => {
    const tools = catalog.tools as unknown as { id: string; name: string; description: string; category: string; keywords: string[] }[];
    const tasks = taskEntries(tools);
    expect(tasks).toHaveLength(58);
    expect(tasks.find((t) => t.id === 'pdf.delete_pages')).toMatchObject({ name: 'Delete Pages', task_of: 'pdf.reorder' });
    const docs = [...tools, ...tasks].map((t) => ({ doc: makeDoc({ ...t, keywords: 'task_of' in t ? [] : t.keywords }), item: t }));
    for (const [query, id] of [
      ['Delete Pages', 'pdf.delete_pages'], ['Remove PDF Password', 'pdf.unlock'], ['Remove Audio', 'video.remove_audio'],
      ['HTML to Markdown', 'text.html_to_markdown'], ['Reorder Pages', 'pdf.reorder'], ['Contact Sheet', 'image.contact_sheet'], ['Video Thumbnail', 'video.thumbnail'],
    ]) {
      expect(search(docs, query, { limit: 5 })[0]?.item.id, query).toBe(id);
    }
  });
});

describe('conditions of merged tools', () => {
  it('show a field for each task under its own condition', () => {
    const cond = { param: 'task', values: ['a'], or: [{ param: 'task', values: ['b'], also: [{ param: 'format', values: ['wav'] }] }] };
    expect(holds(cond, { task: 'a' })).toBe(true);
    expect(holds(cond, { task: 'b', format: 'wav' })).toBe(true);
    expect(holds(cond, { task: 'b', format: 'mp3' })).toBe(false);
    expect(holds(cond, { task: 'c', format: 'wav' })).toBe(false);
  });

  it('mark a field required, or one file, for the tasks that need it', () => {
    const p = { name: 'input', label: 'Input', type: 'file', multiple: true,
      required_if: { param: 'task', values: ['a'] }, single_if: { param: 'task', values: ['b'] } } as ParamSpec;
    expect(effectiveParam(p, { task: 'a' })).toMatchObject({ required: true, multiple: true });
    expect(effectiveParam(p, { task: 'b' })).toMatchObject({ multiple: false });
    expect(effectiveParam(p, { task: 'b' }).required).toBeFalsy();
  });
});
