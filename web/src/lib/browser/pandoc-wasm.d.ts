declare module '*pandoc-wasm/src/core.js' {
  interface PandocEngine {
    convert(
      options: Record<string, unknown>, stdin: string | null, files: Record<string, Blob>,
    ): Promise<{ stdout: string; stderr: string; warnings: { verbosity: string; pretty: string }[]; files: Record<string, Blob> }>;
  }
  export function createPandocInstance(bytes: ArrayBuffer): Promise<PandocEngine>;
}
