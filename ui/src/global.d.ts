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
  }
  interface WindowEventMap {
    "ms-request-switch-view": CustomEvent<{ view: string }>;
    "ms-view-changed": CustomEvent<{ view: string }>;
    "ms-tasks-count-changed": CustomEvent<{ count: number }>;
    "ms-catalog-dup-status": CustomEvent<{
      status?: string;
      pct?: number;
      count?: number | null;
      scanned?: boolean;
    }>;
    "ms-faces-enabled-changed": CustomEvent<{ enabled: boolean }>;
    "ms-open-organize-subtab": CustomEvent<{ subtab: string }>;
    "ms-org-tool-activated": CustomEvent<{ tool: string }>;
  }
  interface HTMLSelectElement {
    _msPatched?: boolean;
    _msSync?: () => void;
  }
}

export {};
