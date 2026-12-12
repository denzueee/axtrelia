import type { ReactNode } from "react";

import { ApiError } from "../lib/api.ts";

export type Tone = "ok" | "warn" | "danger" | "info";

/** Status is never colour alone: a badge always carries its word. */
export function Badge({ tone, children }: { tone: Tone; children: ReactNode }) {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}

export function Logo() {
  return (
    <span className="logo">
      <svg viewBox="0 0 28 28" width="30" height="30" aria-hidden="true">
        <rect width="28" height="28" rx="8" className="logo-box" />
        <path d="M8 8l6 6-6 6M14 14h6" className="logo-line" />
        <circle cx="8" cy="8" r="3" />
        <circle cx="8" cy="20" r="3" />
        <circle cx="20" cy="14" r="3" />
      </svg>
      Axtrelia
    </span>
  );
}

/** The server's safe message, and the request id that finds it in the logs. */
export function ErrorNotice({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  const known = error instanceof ApiError ? error : undefined;
  return (
    <div className="notice notice-danger" role="alert">
      <strong>{known?.message ?? "Something went wrong."}</strong>
      {known?.requestId && <code>{known.requestId}</code>}
      {onRetry && (
        <button type="button" className="button" onClick={onRetry}>
          Try again
        </button>
      )}
    </div>
  );
}

export function Loading({ label }: { label: string }) {
  return (
    <div className="loading" role="status" aria-label={label}>
      <span className="skeleton" />
      <span className="skeleton" />
      <span className="skeleton" />
    </div>
  );
}

export function PageHead({
  title,
  subtitle,
  children,
}: {
  title: string;
  subtitle?: string;
  children?: ReactNode;
}) {
  return (
    <div className="page-head">
      <div>
        <h1>{title}</h1>
        {subtitle && <p>{subtitle}</p>}
      </div>
      <div className="actions">{children}</div>
    </div>
  );
}
