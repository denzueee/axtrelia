/** The control API, as the app uses it. Errors keep the server's safe message and request id. */

export interface Issue {
  field: string | null;
  issue: string;
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly details: Issue[];
  readonly requestId: string;

  constructor(status: number, code: string, message: string, details: Issue[], requestId: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.details = details;
    this.requestId = requestId;
  }
}

export interface Api {
  get<T>(path: string): Promise<T>;
  post<T>(path: string, body?: unknown): Promise<T>;
  patch<T>(path: string, body: unknown): Promise<T>;
  delete(path: string): Promise<void>;
}

interface Envelope {
  data?: unknown;
  error?: { code?: string; message?: string; details?: Issue[] | null; request_id?: string };
}

export function createApi(
  token: () => Promise<string | null>,
  onSignedOut: () => void,
  fetcher: typeof fetch = (...args) => fetch(...args),
): Api {
  const signedOut = () => {
    onSignedOut();
    return new ApiError(401, "UNAUTHENTICATED", "Sign in again.", [], "");
  };

  async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
    const access = await token();
    if (!access) throw signedOut();

    const headers: Record<string, string> = { Authorization: `Bearer ${access}` };
    if (body !== undefined) headers["Content-Type"] = "application/json";

    let response: Response;
    try {
      response = await fetcher(`/api/v1${path}`, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
      });
    } catch {
      throw new ApiError(0, "NETWORK", "The server could not be reached.", [], "");
    }
    if (response.status === 204) return undefined as T;

    const envelope = (await response.json().catch(() => null)) as Envelope | null;
    if (response.ok && envelope) return envelope.data as T;
    if (response.status === 401) throw signedOut();
    const error = envelope?.error;
    throw new ApiError(
      response.status,
      error?.code ?? "UNKNOWN",
      error?.message ?? "The request failed.",
      error?.details ?? [],
      error?.request_id ?? "",
    );
  }

  return {
    get: (path) => request("GET", path),
    post: (path, body) => request("POST", path, body),
    patch: (path, body) => request("PATCH", path, body),
    delete: (path) => request("DELETE", path),
  };
}
