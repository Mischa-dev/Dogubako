import type { ToolInfo } from '../types';

export function refinePoppler(tool: ToolInfo): ToolInfo {
  if (tool.id !== 'pdf.to_images') return tool;
  return {
    ...tool,
    description: 'Render selected PDF pages as PNG or JPEG images at a chosen resolution.',
    params: tool.params.map(p => {
      if (p.name === 'transparent') return { ...p, unavailable: 'The browser renderer produces opaque page backgrounds.' };
      if (p.name === 'format' && p.type === 'enum') return { ...p, options: p.options.filter(o => o.value !== 'tiff') };
      return p;
    }),
  };
}
