import { describe, expect, it } from 'vitest';
import { currentToolId, migrateToolIds, retiredTool } from '../lib/toolAliases';

describe('retired tool ids', () => {
  it('open the replacement set up as the old tool was', () => {
    expect(retiredTool('system.cpu')).toEqual({ id: 'system.overview', preset: { section: 'cpu' } });
    expect(retiredTool('files.archive_list')?.preset).toEqual({ list_only: true });
    expect(retiredTool('image.resize')).toBeUndefined();
    expect(retiredTool('constructor')).toBeUndefined();
  });

  it('map favorites and recents to current ids without duplicates', () => {
    expect(currentToolId('dev.hash')).toBe('files.hash');
    expect(migrateToolIds(['dev.hash', 'files.hash', 'image.resize'])).toEqual(['files.hash', 'image.resize']);
  });
});
