/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** "1" when the build also writes dist/THIRD-PARTY-LICENSES.txt. */
  readonly VITE_THIRD_PARTY_LICENSES?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
