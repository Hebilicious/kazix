export type InitInput = BufferSource | WebAssembly.Module;

export interface SyncInitInput {
  module: InitInput;
}

export function initSync(module: SyncInitInput | InitInput): unknown;
export function schema_version(): string;
export function eval_config_json(
  source: string,
  entry_path?: string | null,
  files_json?: string | null,
): string;
export function eval_config_with_host_reader(entry_path: string, source: string): string;
