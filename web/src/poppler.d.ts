declare module 'virtual:dogubako-poppler' {
  export const wasmUrl: string;
  export const fontUrls: Record<string, string>;
  export function start(options: {
    thisProgram: string;
    noExitRuntime: boolean;
    instantiateWasm: (imports: WebAssembly.Imports, ready: (instance: WebAssembly.Instance, module: WebAssembly.Module) => void) => WebAssembly.Exports;
    stdout: (byte: number) => void;
    stderr: (byte: number) => void;
  }): {
    FS: {
      mkdir(path: string): void;
      writeFile(path: string, bytes: Uint8Array, options?: { canOwn: boolean }): void;
      readFile(path: string): Uint8Array<ArrayBuffer>;
      readdir(path: string): string[];
    };
    callMain(args: string[]): number;
  };
}
