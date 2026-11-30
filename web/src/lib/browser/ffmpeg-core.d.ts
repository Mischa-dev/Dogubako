declare module '@ffmpeg/core' {
  export interface CoreFS {
    readdir(path: string): string[];
    stat(path: string): { mode: number };
    isDir(mode: number): boolean;
    mkdir(path: string): void;
    rmdir(path: string): void;
    unlink(path: string): void;
    chdir(path: string): void;
    readFile(path: string): Uint8Array;
    writeFile(path: string, data: Uint8Array, options?: { canOwn: boolean }): void;
  }
  export interface MediaCore {
    FS: CoreFS;
    setLogger(handler: (event: { type: 'stdout' | 'stderr'; message: string }) => void): void;
    setTimeout(milliseconds: number): void;
    reset(): void;
    exec(...args: string[]): number;
    ffprobe(...args: string[]): number;
  }
  export default function createCore(options: { wasmBinary: ArrayBuffer }): Promise<MediaCore>;
}
