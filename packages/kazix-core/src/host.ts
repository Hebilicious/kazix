export type HostFileReader = (relativePath: string) => string | undefined;

let activeReader: HostFileReader | null = null;

export function withHostFileReader<T>(reader: HostFileReader, run: () => T): T {
  const previous = activeReader;
  activeReader = reader;
  try {
    return run();
  } finally {
    activeReader = previous;
  }
}

export function kazix_read_file(relativePath: string): string | undefined {
  return activeReader ? activeReader(relativePath) : undefined;
}
