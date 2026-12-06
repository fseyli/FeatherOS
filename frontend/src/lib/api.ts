import { useApprovalPrompt, type Approval } from "./approval";
export class ApiError extends Error {
  readonly status: number;
  readonly retryAfter: number | null;

  constructor(status: number, message: string, retryAfter: number | null = null) {
    super(message);
    this.status = status;
    this.retryAfter = retryAfter;
  }
}

/** JSON request against the daemon. The session cookie is sent automatically. */
export async function api<T>(
  path: string,
  init: { method?: string; body?: unknown; approval?: string } = {},
): Promise<T> {
  const headers: Record<string, string> = {};
  if (init.body !== undefined) headers["Content-Type"] = "application/json";
  if (init.approval) headers["X-Feather-Approval"] = init.approval;
  const response = await fetch(`/api${path}`, {
    method: init.method ?? (init.body === undefined ? "GET" : "POST"),
    credentials: "same-origin",
    headers,
    body: init.body === undefined ? undefined : JSON.stringify(init.body),
  });

  if (!response.ok) {
    let message = response.statusText || "Request failed";
    let approval: Approval | undefined;
    try {
      const data = (await response.json()) as { error?: string; approval?: Approval };
      approval = data.approval;
      if (data.error) message = data.error;
    } catch {
      // Non-JSON error body; keep the status text.
    }
    // "Approve on your phone": wait for the phone, then repeat the request once.
    if (response.status === 428 && approval && !init.approval) {
      const ok = await useApprovalPrompt.getState().ask(approval);
      if (ok) return api<T>(path, { ...init, approval: `${approval.id}:${approval.nonce}` });
      throw new ApiError(428, "Not approved on your phone", null);
    }
    const retry = response.headers.get("Retry-After");
    throw new ApiError(response.status, message, retry ? Number(retry) : null);
  }

  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export function errorMessage(err: unknown): string {
  if (err instanceof ApiError) return err.message.charAt(0).toUpperCase() + err.message.slice(1);
  if (err instanceof Error) return err.message;
  return "Something went wrong";
}
