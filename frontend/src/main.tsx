import "virtual:tokens.css";
import "./app.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";

import { App } from "./App.tsx";
import { createApi } from "./lib/api.ts";
import { createAuth } from "./lib/auth.ts";
import { loadConfig } from "./lib/config.ts";
import { ServicesContext } from "./services.ts";

const root = createRoot(document.getElementById("root")!);

/** The server refused the token: ask to sign in again, and come back to the same place. */
function signInAgain() {
  const { pathname } = window.location;
  if (pathname === "/sign-in") return;
  window.location.assign(`/sign-in?to=${encodeURIComponent(pathname)}`);
}

loadConfig().then(
  (config) => {
    const auth = createAuth(config);
    const api = createApi(auth.token, signInAgain);
    root.render(
      <StrictMode>
        <ServicesContext.Provider value={{ api, auth }}>
          <BrowserRouter>
            <App />
          </BrowserRouter>
        </ServicesContext.Provider>
      </StrictMode>,
    );
  },
  () => root.render(<p role="alert">The app is not configured: config.json could not be read.</p>),
);
