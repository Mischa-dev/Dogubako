import type { ToolInfo } from '../types';
import type { BrowserHandlers } from './types';

export const imageHandlers: BrowserHandlers = {
  'image.colorspace': async (params, ctx) => (await import('./imageRaster')).convertColorSpace(params, ctx),
};

export function refineImage(tool: ToolInfo): ToolInfo {
  if (!tool.id.startsWith('image.') && !tool.id.startsWith('design.')) return tool;
  const bundledModel = tool.id === 'image.face_detect' || tool.id === 'image.face_blur';
  return {
    ...tool,
    ...(bundledModel ? { requires_model: undefined } : {}),
    params: tool.params.map((param) => {
      if (tool.id === 'image.ocr') {
        if (param.name === 'languages')
          return {
            ...param,
            type: 'enum' as const,
            options: [{ value: 'eng', label: 'English' }],
            default: 'eng',
          };
        if (param.type === 'enum' && param.name === 'psm')
          return {
            ...param,
            options: param.options.map((o) =>
              o.value === '12'
                ? { ...o, unavailable: 'Orientation and script detection requires desktop or server mode.' }
                : o,
            ),
          };
      }
      if (param.type === 'file' && tool.id === 'image.strip_metadata') {
        return { ...param, accept: ['image/jpeg', 'image/png', 'image/webp'] };
      }
      if (param.type !== 'enum') return param;
      if (param.name === 'engine' && tool.id === 'image.metadata') {
        return {
          ...param,
          options: param.options.map((option) =>
            option.value === 'exiftool'
              ? { ...option, unavailable: 'ExifTool requires desktop or server mode.' }
              : option,
          ),
        };
      }
      if (param.name !== 'format') return param;
      return {
        ...param,
        options: param.options.map((option) => ({
          ...option,
          unavailable: option.value === 'heic' ? 'HEIC encoding requires desktop or server mode.' : null,
        })),
      };
    }),
  };
}
