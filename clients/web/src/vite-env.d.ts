/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_API_BASE_URL?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}

/** `package.json` version, injected by Vite (`Baldosa-Client: web/<version>`). */
declare const __BALDOSA_VERSION__: string;
