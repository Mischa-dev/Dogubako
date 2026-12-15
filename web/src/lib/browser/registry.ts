import type { ToolInfo } from '../types';
import type { BrowserHandler } from './types';
import { refineText, textHandlers } from './text';
import { imageHandlers, refineImage } from './image';
import { documentsHandlers, refineDocuments } from './documents';
import { refineMedia } from './mediaOptions';
import { refineFiles } from './files';
import { refinePoppler } from './pdfExtrasSpec';

export const handlers = new Map<string, BrowserHandler>();
for (const group of [textHandlers, imageHandlers, documentsHandlers]) {
  for (const [id, handler] of Object.entries(group)) {
    if (handlers.has(id)) throw new Error(`Duplicate browser tool: ${id}`);
    handlers.set(id, handler);
  }
}

export function refine(tool: ToolInfo): ToolInfo {
  return [refineText, refineFiles, refineMedia, refineImage, refineDocuments, refinePoppler]
    .reduce((spec, refineTool) => refineTool(spec), tool);
}
