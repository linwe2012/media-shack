interface TauriEvent<T> {
  event: string;
  id: number;
  payload: T;
}

type Unlisten = () => void;
type DialogFileOptions = {
  title?: string;
  defaultPath?: string | null;
  filters?: { name: string; extensions: string[] }[];
};

type DragDropPayload =
  | { type: "enter" | "drop"; paths: string[]; position: { x: number; y: number } }
  | { type: "over"; position: { x: number; y: number } }
  | { type: "leave" };

interface DesktopWindow {
  close(): Promise<void>;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<void>;
  isMaximized(): Promise<boolean>;
  isFullscreen(): Promise<boolean>;
  onResized(handler: () => void): Promise<Unlisten>;
  onDragDropEvent(handler: (event: TauriEvent<DragDropPayload>) => void): Promise<Unlisten>;
  onCloseRequested(handler: (event: { preventDefault(): void }) => void): Promise<Unlisten>;
  startDragging(): Promise<void>;
}

interface TauriApi {
  core: {
    invoke<T = unknown>(command: string, args?: Record<string, unknown>): Promise<T>;
  };
  event: {
    listen<T = unknown>(name: string, handler: (event: TauriEvent<T>) => void): Promise<Unlisten>;
  };
  dialog: {
    open(opts: DialogFileOptions & { directory?: boolean; multiple: true }): Promise<string[] | null>;
    open(opts?: DialogFileOptions & { directory?: boolean; multiple?: false }): Promise<string | null>;
    save(opts?: DialogFileOptions): Promise<string | null>;
  };
  window: {
    getCurrentWindow(): DesktopWindow;
  };
}

declare global {
  interface Window {
    __TAURI__: TauriApi;
    readonly __MEDIA_SHACK_UI_TEST__?: boolean;
  }
  interface HTMLSelectElement {
    _msPatched?: boolean;
    _msSync?: () => void;
  }
}

export {};
