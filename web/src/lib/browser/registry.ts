import type { ToolInfo } from '../types';
import type { BrowserHandler } from './types';
import { refineText, textHandlers } from './text';
import { imageHandlers, refineImage } from './image';
import { documentsHandlers, refineDocuments } from './documents';
import { refineMedia } from './mediaOptions';
import { refineFiles } from './files';

export const handlers = new Map<string, BrowserHandler>();
for (const group of [textHandlers, imageHandlers, documentsHandlers]) {
  for (const [id, handler] of Object.entries(group)) {
    // Document handlers may wrap the Rust engine's own handler (with a fallback engine).
    if (handlers.has(id) && !(group === documentsHandlers && id in textHandlers)) {
      throw new Error(`Duplicate browser tool: ${id}`);
    }
    handlers.set(id, handler);
  }
}

export function refine(tool: ToolInfo): ToolInfo {
  return [refineText, refineFiles, refineMedia, refineImage, refineDocuments]
    .reduce((spec, refineTool) => refineTool(spec), tool);
}
