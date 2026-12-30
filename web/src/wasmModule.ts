import wasmUrl from "mimop-wasm/mimop_wasm_bg.wasm?url";

let compiled: Promise<WebAssembly.Module> | undefined;

/**
 * The page and its worker share one download. Two at the same time share a
 * cache entry, and in a private window, whose cache is too small for the
 * file, the failing entry aborts one of them.
 */
export function wasmModule(): Promise<WebAssembly.Module> {
  compiled ??= compile().catch(error => {
    compiled = undefined;
    throw error;
  });
  return compiled;
}

async function compile(): Promise<WebAssembly.Module> {
  const response = await fetch(wasmUrl);
  if (!response.ok) throw new Error(`HTTP ${response.status} for ${wasmUrl}`);
  return WebAssembly.compile(await response.arrayBuffer());
}
