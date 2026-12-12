/** Settings of one installation, read at start from `/config.json`. None of them is secret. */
export interface Config {
  issuer: string;
  clientId: string;
}

export async function loadConfig(fetcher: typeof fetch = (...args) => fetch(...args)) {
  const response = await fetcher("/config.json", { cache: "no-store" });
  if (!response.ok) throw new Error("config.json could not be read");
  const value = (await response.json()) as Partial<Config>;
  if (typeof value.issuer !== "string" || typeof value.clientId !== "string") {
    throw new Error("config.json needs issuer and clientId");
  }
  return { issuer: value.issuer, clientId: value.clientId } satisfies Config;
}
