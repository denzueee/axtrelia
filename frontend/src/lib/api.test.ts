import { describe, expect, test, vi } from "vitest";

import { ApiError, createApi } from "./api.ts";

const reply = (status: number, body?: unknown) =>
  new Response(body === undefined ? null : JSON.stringify(body), { status });

function setup(response: Response | Error, token: string | null = "access-token") {
  const fetcher = vi.fn(async () => {
    if (response instanceof Error) throw response;
    return response;
  });
  const signedOut = vi.fn();
  const api = createApi(async () => token, signedOut, fetcher);
  return { api, fetcher, signedOut };
}

const failure = async (promise: Promise<unknown>) =>
  promise.then(
    () => expect.fail("expected an error"),
    (error: unknown) => error as ApiError,
  );

describe("the API client", () => {
  test("sends the token and unwraps the data", async () => {
    const { api, fetcher } = setup(reply(200, { data: { id: "org_1" } }));
    await expect(api.post("/organizations", { name: "Demo" })).resolves.toEqual({ id: "org_1" });
    expect(fetcher).toHaveBeenCalledWith("/api/v1/organizations", {
      method: "POST",
      headers: { Authorization: "Bearer access-token", "Content-Type": "application/json" },
      body: '{"name":"Demo"}',
    });
  });

  test("keeps the code, the fields and the request id of a refusal", async () => {
    const details = [{ field: "config/base_url", issue: "address_not_allowed" }];
    const { api, signedOut } = setup(
      reply(422, {
        error: { code: "VALIDATION_FAILED", message: "No.", details, request_id: "req_1" },
      }),
    );
    const error = await failure(api.get("/x"));
    expect(error).toMatchObject({
      status: 422,
      code: "VALIDATION_FAILED",
      details,
      requestId: "req_1",
    });
    expect(signedOut).not.toHaveBeenCalled();
  });

  test("signs out on a 401 and when there is no token, without calling the server", async () => {
    const refused = setup(reply(401, { error: { code: "UNAUTHENTICATED" } }));
    await failure(refused.api.get("/me"));
    expect(refused.signedOut).toHaveBeenCalledOnce();

    const without = setup(reply(200, { data: 1 }), null);
    await failure(without.api.get("/me"));
    expect(without.fetcher).not.toHaveBeenCalled();
    expect(without.signedOut).toHaveBeenCalledOnce();
  });

  test("reports an unreachable server and an answer that is not the API's", async () => {
    expect((await failure(setup(new TypeError("down")).api.get("/x"))).code).toBe("NETWORK");
    const gateway = new Response("<html>bad gateway</html>", { status: 502 });
    expect(await failure(setup(gateway).api.get("/x"))).toMatchObject({
      status: 502,
      message: "The request failed.",
    });
  });

  test("accepts an answer without a body", async () => {
    await expect(setup(reply(204)).api.delete("/x")).resolves.toBeUndefined();
  });
});
