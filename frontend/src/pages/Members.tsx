/** Who belongs to the organization, and what each of them may do, and where. */
import { type FormEvent, useState } from "react";

import { useTenant } from "../components/Shell.tsx";
import { Badge, ErrorNotice, Loading, PageHead } from "../components/ui.tsx";
import {
  type Binding,
  type Member,
  type Places,
  type Role,
  SCOPE_WORD,
  type ScopeType,
  expiryWord,
  orgApiPath,
  placesFor,
  placesOf,
  roleWord,
  scopeName,
} from "../lib/govern.ts";
import { type Environment, loadEnvironments, loadTree } from "../lib/tenant.ts";
import { useKept, useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";

export function Members() {
  const { api } = useServices();
  const { organization } = useTenant();
  const base = orgApiPath(organization.id);
  const load = useLoad(`${base}/members`, async () => {
    const [members, roles, tree] = await Promise.all([
      api.get<Member[]>(`${base}/members`),
      api.get<Role[]>(`${base}/roles`),
      loadTree(api, organization.id),
    ]);
    const environments: Environment[] = (
      await Promise.all(
        tree.flatMap((node) =>
          node.projects.map((project) => loadEnvironments(api, organization.id, project.id)),
        ),
      )
    ).flat();
    return { members, roles, places: placesOf(organization, tree, environments) };
  });
  const shown = useKept(base, load.data);

  return (
    <>
      <PageHead title="Members" subtitle={`Who can do what in ${organization.name}`} />
      {load.error !== undefined && <ErrorNotice error={load.error} onRetry={load.reload} />}
      {!shown && load.error === undefined && <Loading label="Loading members" />}
      {shown && <AddMember base={base} onAdded={load.reload} />}
      <ul className="cards cards-wide">
        {shown?.members.map((member) => (
          <MemberCard
            key={member.id}
            base={base}
            member={member}
            roles={shown.roles}
            places={shown.places}
            onChanged={load.reload}
          />
        ))}
      </ul>
    </>
  );
}

function AddMember({ base, onAdded }: { base: string; onAdded: () => void }) {
  const { api } = useServices();
  const [userId, setUserId] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const [added, setAdded] = useState(false);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!userId.trim()) return;
    setBusy(true);
    setError(undefined);
    setAdded(false);
    try {
      await api.post(`${base}/members`, { user_id: userId.trim() });
      setUserId("");
      setAdded(true);
      onAdded();
    } catch (failure) {
      setError(failure);
    }
    setBusy(false);
  }

  return (
    <form className="card runform" onSubmit={(event) => void submit(event)} noValidate>
      <h2>Add a person</h2>
      <div className="field">
        <label htmlFor="member-user">Their user id</label>
        <input
          id="member-user"
          value={userId}
          placeholder="usr_…"
          onChange={(event) => setUserId(event.target.value)}
        />
        <small className="help">
          They have to have signed in once. They find the id in Settings, under Your account, and
          send it to you. A new member can do nothing until you give them a role.
        </small>
      </div>
      <div aria-live="polite">
        {error !== undefined && <ErrorNotice error={error} />}
        {added && <p className="help">Added. Give them a role below.</p>}
      </div>
      <div className="actions">
        <button type="submit" className="button button-primary" disabled={busy || !userId.trim()}>
          {busy ? "Adding…" : "Add the person"}
        </button>
      </div>
    </form>
  );
}

function MemberCard({
  base,
  member,
  roles,
  places,
  onChanged,
}: {
  base: string;
  member: Member;
  roles: Role[];
  places: Places;
  onChanged: () => void;
}) {
  const { api } = useServices();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const [granting, setGranting] = useState(false);
  const name = member.display_name ?? member.user_id;
  const suspended = member.status === "suspended";

  async function act(action: () => Promise<unknown>) {
    setBusy(true);
    setError(undefined);
    try {
      await action();
      onChanged();
    } catch (failure) {
      setError(failure);
    }
    setBusy(false);
  }

  const setStatus = (status: "active" | "suspended") =>
    act(() => api.post(`${base}/members/${member.id}/status`, { status }));

  return (
    <li className="card" aria-label={name}>
      <div className="card-head">
        <div>
          <h2>{name}</h2>
          <p className="help">{member.user_id}</p>
        </div>
        <Badge tone={suspended ? "warn" : "ok"}>{suspended ? "Suspended" : "Active"}</Badge>
      </div>

      <h3>Roles</h3>
      {member.role_bindings.length === 0 ? (
        <p className="help">No role yet, so this person can see nothing.</p>
      ) : (
        <ul className="grants">
          {member.role_bindings.map((binding) => (
            <GrantRow
              key={binding.id}
              base={base}
              member={member}
              binding={binding}
              places={places}
              busy={busy}
              act={act}
            />
          ))}
        </ul>
      )}

      <div aria-live="polite">{error !== undefined && <ErrorNotice error={error} />}</div>

      {granting ? (
        <GrantForm
          base={base}
          member={member}
          roles={roles}
          places={places}
          onDone={() => {
            setGranting(false);
            onChanged();
          }}
          onCancel={() => setGranting(false)}
        />
      ) : (
        <div className="actions">
          <button type="button" className="button" onClick={() => setGranting(true)}>
            Give a role to {name}
          </button>
          <button
            type="button"
            className="button button-ghost"
            disabled={busy}
            onClick={() => void setStatus(suspended ? "active" : "suspended")}
          >
            {suspended ? `Reactivate ${name}` : `Suspend ${name}`}
          </button>
        </div>
      )}
    </li>
  );
}

function GrantRow({
  base,
  member,
  binding,
  places,
  busy,
  act,
}: {
  base: string;
  member: Member;
  binding: Binding;
  places: Places;
  busy: boolean;
  act: (action: () => Promise<unknown>) => Promise<void>;
}) {
  const { api } = useServices();
  const [confirming, setConfirming] = useState(false);
  const ended = expiryWord(binding.expires_at, new Date());
  const label = `${roleWord(binding.role)}, ${scopeName(binding, places)}`;
  return (
    <li className="grant">
      <span>
        <strong>{roleWord(binding.role)}</strong>
        <span className="help">
          {" "}
          · {SCOPE_WORD[binding.scope_type]}: {scopeName(binding, places)}
          {ended ? ` · ${ended}` : ""}
        </span>
      </span>
      {confirming ? (
        <span className="actions">
          <button
            type="button"
            className="button button-danger"
            disabled={busy}
            onClick={() =>
              void act(() => api.delete(`${base}/members/${member.id}/role-bindings/${binding.id}`))
            }
          >
            Take it away
          </button>
          <button type="button" className="button" onClick={() => setConfirming(false)}>
            Keep it
          </button>
        </span>
      ) : (
        <button
          type="button"
          className="button button-ghost"
          aria-label={`Remove ${label}`}
          onClick={() => setConfirming(true)}
        >
          Remove
        </button>
      )}
    </li>
  );
}

function GrantForm({
  base,
  member,
  roles,
  places,
  onDone,
  onCancel,
}: {
  base: string;
  member: Member;
  roles: Role[];
  places: Places;
  onDone: () => void;
  onCancel: () => void;
}) {
  const { api } = useServices();
  // Nothing is chosen for the person: the first role in the list is owner.
  const [role, setRole] = useState("");
  const [type, setType] = useState<ScopeType>("organization");
  const [scope, setScope] = useState(places.organization.id);
  const [until, setUntil] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const choices = placesFor(type, places);
  const chosen = roles.find((r) => r.name === role);

  function pickType(next: ScopeType) {
    setType(next);
    setScope(placesFor(next, places)[0]?.id ?? "");
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError(undefined);
    try {
      await api.post(`${base}/members/${member.id}/role-bindings`, {
        role,
        scope_type: type,
        scope_id: scope,
        // The grant ends at the close of the chosen day, in UTC.
        expires_at: until ? `${until}T23:59:59Z` : null,
      });
      onDone();
    } catch (failure) {
      setError(failure);
      setBusy(false);
    }
  }

  return (
    <form className="runform" onSubmit={(event) => void submit(event)} noValidate>
      <div className="field">
        <label htmlFor={`role-${member.id}`}>Role</label>
        <select id={`role-${member.id}`} value={role} onChange={(e) => setRole(e.target.value)}>
          <option value="">Choose a role…</option>
          {roles.map((r) => (
            <option key={r.name} value={r.name}>
              {roleWord(r.name)}
            </option>
          ))}
        </select>
        {chosen && (
          <details>
            <summary>What {roleWord(chosen.name)} may do</summary>
            <ul className="permissions">
              {chosen.permissions.map((p) => (
                <li key={p.permission}>
                  {p.permission}
                  {p.restricted ? " (outside production only)" : ""}
                </li>
              ))}
            </ul>
          </details>
        )}
      </div>
      <div className="field">
        <label htmlFor={`type-${member.id}`}>Covers</label>
        <select
          id={`type-${member.id}`}
          value={type}
          onChange={(e) => pickType(e.target.value as ScopeType)}
        >
          {(Object.keys(SCOPE_WORD) as ScopeType[]).map((t) => (
            <option key={t} value={t}>
              {SCOPE_WORD[t]}
            </option>
          ))}
        </select>
      </div>
      {type !== "organization" && (
        <div className="field">
          <label htmlFor={`scope-${member.id}`}>{SCOPE_WORD[type]}</label>
          <select
            id={`scope-${member.id}`}
            value={scope}
            onChange={(e) => setScope(e.target.value)}
          >
            {choices.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </div>
      )}
      <div className="field">
        <label htmlFor={`until-${member.id}`}>Until (optional)</label>
        <input
          id={`until-${member.id}`}
          type="date"
          value={until}
          onChange={(e) => setUntil(e.target.value)}
        />
        <small className="help">Leave empty for a grant that does not end.</small>
      </div>
      <div aria-live="polite">{error !== undefined && <ErrorNotice error={error} />}</div>
      <div className="actions">
        <button
          type="submit"
          className="button button-primary"
          disabled={busy || !role || (type !== "organization" && !scope)}
        >
          {busy ? "Giving…" : "Give the role"}
        </button>
        <button type="button" className="button button-ghost" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}
