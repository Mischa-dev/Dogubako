// This snapshot is generated from the native registry by site/scripts/gen-tools.mjs.
import snapshot from '../../../site/public/tools.json';
import type { ToolInfo } from './types';

export const browserCatalogVersion = snapshot.version;

export function browserCatalog(ids: Iterable<string>): ToolInfo[] {
  const requested = new Set(ids);
  const tools: ToolInfo[] = [];
  for (const spec of snapshot.tools) {
    if (!requested.delete(spec.id)) continue;
    tools.push({
      ...structuredClone(spec) as unknown as ToolInfo,
      platforms: ['browser'],
      permissions: [],
      requires: [],
      execution: 'browser',
      availability: { available: true, platform_supported: true },
    });
  }
  if (requested.size) throw new Error(`Missing browser tool specifications: ${Array.from(requested).join(', ')}`);
  return tools;
}
