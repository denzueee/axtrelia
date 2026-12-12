import { createContext, useContext } from "react";

import type { Api } from "./lib/api.ts";
import type { Auth } from "./lib/auth.ts";

export interface Services {
  api: Api;
  auth: Auth;
}

export const ServicesContext = createContext<Services | null>(null);

export function useServices(): Services {
  const services = useContext(ServicesContext);
  if (!services) throw new Error("services are not provided");
  return services;
}
