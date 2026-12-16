import aliases from './tool-aliases.json';

/**
 * Retired tool ids and the tools that replaced them (generated from
 * `dogubako tools aliases`; a Rust test keeps it in step). Old favorites,
 * recents and links keep working through it.
 */
const ALIASES: Record<string, string> = aliases;

/** The current id for a tool id that may have been retired. */
export function currentToolId(id: string): string {
  return ALIASES[id] ?? id;
}

/** Ids mapped to current ones, without duplicates, order kept. */
export function migrateToolIds(ids: string[]): string[] {
  return [...new Set(ids.map(currentToolId))];
}
