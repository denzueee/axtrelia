import { describe, expect, test } from "vitest";

import { type Runtime, enrolCommand, healthOf } from "./runtimes.ts";

const runtime = (change: Partial<Runtime>): Runtime => ({
  id: "rtm_1",
  environment_id: "env_1",
  name: "Boiler room",
  poll_seconds: 30,
  status: "active",
  enrolled_at: "2026-01-01T00:00:00Z",
  last_seen_at: "2026-01-01T00:00:00Z",
  bundle_sequence: 1,
  buffered: 0,
  dropped: 0,
  created_at: "2026-01-01T00:00:00Z",
  ...change,
});

const at = (seconds: number) => new Date(Date.parse("2026-01-01T00:00:00Z") + seconds * 1000);

describe("what to say about a runtime", () => {
  test("a runtime that was just heard from is online", () => {
    expect(healthOf(runtime({}), at(5))).toEqual({ tone: "ok", word: "Online" });
  });

  test("it stays online for a few polls, then is offline", () => {
    // 30 s polls: three of them and some slack.
    expect(healthOf(runtime({}), at(100)).word).toBe("Online");
    expect(healthOf(runtime({}), at(101)).word).toBe("Offline");
    expect(healthOf(runtime({ poll_seconds: 5 }), at(30)).word).toBe("Offline");
    expect(healthOf(runtime({ poll_seconds: 600 }), at(1800)).word).toBe("Online");
  });

  test("a runtime that enrolled and never spoke is offline, not unknown", () => {
    expect(healthOf(runtime({ last_seen_at: null }), at(0))).toEqual({
      tone: "warn",
      word: "Offline",
    });
  });

  test("waiting and revoked do not depend on the clock", () => {
    expect(healthOf(runtime({ status: "pending", last_seen_at: null }), at(9999)).word).toBe(
      "Waiting for enrolment",
    );
    expect(healthOf(runtime({ status: "revoked" }), at(0))).toEqual({
      tone: "danger",
      word: "Revoked",
    });
  });
});

test("the enrol command carries the address and the token", () => {
  expect(enrolCommand("https://axtrelia.example", "axe1.a.b.c")).toBe(
    "axtrelia-edge enrol --control https://axtrelia.example --token axe1.a.b.c",
  );
});
