# Spike 3: durable runs in PostgreSQL

Date: 2026-12-12. Question: can a small engine keep a run's state in PostgreSQL so that a worker killed half way is picked up again, and so that a delivery that arrives twice has one effect?

## Result: yes `[verified]`

Built in the `workflows` crate and run against a real PostgreSQL by its tests, including a run whose worker is killed during a call.

## How it works

- A run is a row in `executions` with a copy of the definition, and one row in `execution_steps` per node that ran. The path through the definition is not stored; it is replayed from the start, skipping steps that succeeded, so there is no cursor to lose.
- Before an input or output node runs, its step is written as `running`. When it returns, the outcome is written. Only then does the run move on.
- A worker owns a run through `lease_until` and `claimed_by`. Every write renews the lease and carries `claimed_by` in its `WHERE`, so a worker whose lease was taken over cannot write any more: its next write finds nothing to update and it stops.
- A run found `running` with an expired lease is picked up by any worker. Steps that succeeded are not run again. A step found `running` was cut short and runs again as the next attempt.
- The idempotency key of a step is `<execution>:<node>` and does not change between attempts, so a receiver that honours it makes the effect once. This is at-least-once delivery with an idempotent receiver, as NFR-04 says.
- A trigger delivered twice carries one key. A unique index on `(organization, workflow, key)` and `INSERT ... ON CONFLICT DO NOTHING` make two concurrent deliveries one run, and only the delivery that created it is told so.

## Things to know

- The lease must be longer than any single step. A step that outlasts it may be repeated by another worker; the key still makes the effect once.
- Finding unfinished runs of every organization needs a read across tenants. A second policy on `executions` alone lets a dispatcher scope read that table, never write it. The scan only names the organization; the work is done in that organization's own context. A test pins what the scope can and cannot touch.
- Step outputs live in the database for later steps, so a step output above 64 KiB fails the step instead of being cut.
- PostgreSQL checks a `RESTRICT` foreign key while a cascade runs, and `NO ACTION` too, so an environment is removed only after its data points are (see migration 0004).

## Not done

Timers, loops, waiting for a person, and parallel branches. The node set stays small, as ADR-006 says.
