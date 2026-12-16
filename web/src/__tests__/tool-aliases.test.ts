import { describe, expect, it } from 'vitest';
import { currentToolId, migrateParams, migrateToolIds, retiredTool } from '../lib/toolAliases';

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
  });
});
