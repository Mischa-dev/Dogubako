declare module 'tesseract.js-core/tesseract-core-lstm.js' {
  interface Api {
    Init(path: string | null, language: string, mode: number): number;
    SetVariable(name: string, value: string): boolean;
    SetImageFile(orientation: number, angle: number): number;
    Recognize(monitor: null): number;
    GetUTF8Text(): string;
    GetTSVText(): string;
    GetHOCRText(): string;
    End(): void;
  }
  interface Renderer {
    BeginDocument(title: string): boolean;
    AddImage(api: Api): boolean;
    EndDocument(): boolean;
  }
  export interface Core {
    FS: {
      writeFile(path: string, bytes: Uint8Array): void;
      readFile(path: string): Uint8Array;
      unlink(path: string): void;
    };
    TessBaseAPI: new () => Api;
    TessPDFRenderer: new (base: string, fontDir: string, textOnly: boolean) => Renderer;
    destroy(object: Api | Renderer): void;
  }
  export default function createCore(options: { wasmBinary: Uint8Array }): Promise<Core>;
}
