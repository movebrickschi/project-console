import { ErrorCode } from "./generated";

/** Normalized failure shape used by every store and view. */
export interface DaemonError {
  code: number;
  message: string;
  /** Field path reported by daemon-side validation, when available. */
  field?: string;
  data?: unknown;
}

const UNKNOWN_MESSAGE = "发生未知错误";

function readString(source: Record<string, unknown>, key: string): string | undefined {
  const value = source[key];
  return typeof value === "string" && value.length > 0 ? value : undefined;
}

/** Converts anything thrown by `invoke` into a stable error object. */
export function toDaemonError(error: unknown): DaemonError {
  if (typeof error === "string") {
    return { code: ErrorCode.InternalError, message: error };
  }
  if (error instanceof Error) {
    return { code: ErrorCode.InternalError, message: error.message || UNKNOWN_MESSAGE };
  }
  if (error !== null && typeof error === "object") {
    const source = error as Record<string, unknown>;
    const code = typeof source["code"] === "number" ? source["code"] : ErrorCode.InternalError;
    const message = readString(source, "message") ?? UNKNOWN_MESSAGE;
    const data = source["data"];
    const field =
      data !== null && typeof data === "object"
        ? readString(data as Record<string, unknown>, "field")
        : undefined;
    return {
      code,
      message,
      ...(field === undefined ? {} : { field }),
      ...(data === undefined ? {} : { data }),
    };
  }
  return { code: ErrorCode.InternalError, message: UNKNOWN_MESSAGE };
}

/** True when the failure means "retry once the daemon is reachable again". */
export function isUnavailable(error: DaemonError): boolean {
  return (
    error.code === ErrorCode.ServerUnavailable ||
    error.code === ErrorCode.IncompatibleProtocol ||
    error.code === ErrorCode.Unauthenticated
  );
}

/** True for user-fixable validation failures. */
export function isValidation(error: DaemonError): boolean {
  return error.code === ErrorCode.Validation || error.code === ErrorCode.InvalidParams;
}

/** True when the requested entity is gone. */
export function isNotFound(error: DaemonError): boolean {
  return error.code === ErrorCode.NotFound;
}

/** True when the daemon refused because of a state conflict. */
export function isConflict(error: DaemonError): boolean {
  return error.code === ErrorCode.Conflict;
}
