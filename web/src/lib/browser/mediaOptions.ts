import type { ToolInfo } from '../types';

/** Capabilities of the single-threaded FFmpeg 5.1.4 build bundled for
 * standalone jobs. Other options use the same software encoders as native. */
export function refineMedia(tool: ToolInfo): ToolInfo {
  if (tool.category !== 'video' && tool.category !== 'audio') return tool;
  return {
    ...tool,
    params: tool.params.map(param => {
      if (param.type !== 'enum') return param;
      return { ...param, options: param.options.map(option => {
        let reason: string | undefined;
        if (param.name === 'hardware' && !['none', 'auto'].includes(option.value)) {
          reason = 'Browser jobs use software encoding.';
        } else if (['video_codec', 'codec'].includes(param.name) && option.value === 'av1') {
          reason = 'The bundled FFmpeg has no AV1 encoder.';
        } else if (tool.id === 'video.rotate' && param.name === 'method' && option.value === 'metadata') {
          reason = 'Changing the rotation metadata requires a newer FFmpeg.';
        } else if (tool.id === 'video.stabilize' && option.value === 'vidstab') {
          reason = 'Browser stabilization uses the deshake filter.';
        } else if (tool.id === 'audio.speed' && option.value === 'rubberband') {
          reason = 'Browser speed changes use the atempo filter.';
        }
        return reason ? { ...option, unavailable: reason } : option;
      }) };
    }),
  };
}
