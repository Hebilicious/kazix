export class KazixConfigError extends Error {
  readonly sourceName: string;

  constructor(message: string, sourceName = "kazix.pkl", options?: ErrorOptions) {
    super(message, options);
    this.name = "KazixConfigError";
    this.sourceName = sourceName;
  }
}

export function toKazixConfigError(error: unknown, sourceName: string): KazixConfigError {
  if (error instanceof KazixConfigError) {
    return error;
  }
  if (typeof error === "string") {
    return new KazixConfigError(error, sourceName);
  }
  if (error instanceof Error) {
    return new KazixConfigError(error.message, sourceName, { cause: error });
  }
  return new KazixConfigError(String(error), sourceName);
}
