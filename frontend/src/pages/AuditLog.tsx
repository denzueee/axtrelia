/** What was done in the organization, by whom, and whether it was allowed. */
import { type FormEvent, useState } from "react";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import {
  type AuditEntry,
  type AuditPage,
  type Outcome,
  actorWord,
  auditQuery,
  orgApiPath,
} from "../lib/govern.ts";
import { useLoad } from "../lib/useLoad.ts";
import { when } from "../lib/workflows.ts";
import { useServices } from "../services.ts";

const TONE = { allowed: "ok", denied: "danger", failed: "warn" } as const;
const WORD: Record<Outcome, string> = { allowed: "Allowed", denied: "Refused", failed: "Failed" };

export function AuditLog() {
  const { api } = useServices();
  const { organization } = useTenant();
  const base = `${orgApiPath(organization.id)}/audit-events`;
  const [action, setAction] = useState("");
  const [outcome, setOutcome] = useState("");
  /** What the list was last asked with, so typing does not ask at every key. */
  const [asked, setAsked] = useState({ action: "", outcome: "" });
  const key = `${base}?${auditQuery(asked)}`;
  const first = useLoad(key, () => api.get<AuditPage>(key));
  /** Older pages, loaded on request, for the filter they were asked with. */
  const [later, setLater] = useState<{ key: string; entries: AuditEntry[]; next: string | null }>();
  const [failure, setFailure] = useState<unknown>();
  const [more, setMore] = useState(false);
  const mine = later?.key === key ? later : undefined;
  const entries = first.data && [...first.data.events, ...(mine?.entries ?? [])];
  const next = mine ? mine.next : (first.data?.next ?? null);
  const error = first.error ?? failure;

  async function older() {
    setMore(true);
    setFailure(undefined);
    try {
      const page = await api.get<AuditPage>(`${base}?${auditQuery({ ...asked, before: next })}`);
      setLater({ key, entries: [...(mine?.entries ?? []), ...page.events], next: page.next });
    } catch (problem) {
      setFailure(problem);
    }
    setMore(false);
  }

  const filter = (event: FormEvent) => {
    event.preventDefault();
    // Older pages belong to the answer they came after; a new question starts from the top.
    setLater(undefined);
    setAsked({ action, outcome });
  };

  return (
    <>
      <PageHead title="Audit log" subtitle={`Everything that was done in ${organization.name}`} />
      <form className="filters" onSubmit={filter}>
        <div className="field">
          <label htmlFor="audit-action">Action starts with</label>
          <input
            id="audit-action"
            value={action}
            placeholder="runtime."
            maxLength={100}
            onChange={(event) => setAction(event.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="audit-outcome">Outcome</label>
          <select
            id="audit-outcome"
            value={outcome}
            onChange={(event) => setOutcome(event.target.value)}
          >
            <option value="">Any</option>
            <option value="allowed">Allowed</option>
            <option value="denied">Refused</option>
            <option value="failed">Failed</option>
          </select>
        </div>
        <button type="submit" className="button">
          Filter
        </button>
      </form>
      {error !== undefined && <ErrorNotice error={error} />}
      {!entries && error === undefined && <Loading label="Loading the audit log" />}
      {entries?.length === 0 && (
        <div className="card empty">
          <h2>Nothing matches</h2>
          <p>No entry has this action or outcome. Clear the filter to see everything.</p>
        </div>
      )}
      {entries && entries.length > 0 && (
        <table className="points audit">
          <caption className="visually-hidden">Audit log, newest first</caption>
          <thead>
            <tr>
              <th scope="col">When</th>
              <th scope="col">Who</th>
              <th scope="col">Action</th>
              <th scope="col">On</th>
              <th scope="col">Outcome</th>
            </tr>
          </thead>
          <tbody>
            {entries.map((entry) => (
              <Row key={entry.id} entry={entry} />
            ))}
          </tbody>
        </table>
      )}
      {next && (
        <div className="actions">
          <button type="button" className="button" disabled={more} onClick={() => void older()}>
            {more ? "Loading…" : "Show older entries"}
          </button>
        </div>
      )}
    </>
  );
}

function Row({ entry }: { entry: AuditEntry }) {
  const hasDetail = entry.detail !== null && entry.detail !== undefined;
  return (
    <tr>
      <td>{when(entry.at)}</td>
      <td>{actorWord(entry)}</td>
      <th scope="row">
        {entry.action}
        {(hasDetail || entry.request_id) && (
          <details>
            <summary>Details</summary>
            {entry.request_id && <p className="help">Request {entry.request_id}</p>}
            {hasDetail && <pre className="target">{JSON.stringify(entry.detail, null, 2)}</pre>}
          </details>
        )}
      </th>
      <td>{entry.resource_type ?? "—"}</td>
      <td>
        <Badge tone={TONE[entry.outcome]}>{WORD[entry.outcome]}</Badge>
      </td>
    </tr>
  );
}
