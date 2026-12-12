import { useEffect, useState } from "react";
import { Link, Navigate, Outlet, Route, Routes, useLocation } from "react-router";

import { Shell } from "./components/Shell.tsx";
import { Loading } from "./components/ui.tsx";
import { AssetForm } from "./pages/AssetForm.tsx";
import { ConnectionForm } from "./pages/ConnectionForm.tsx";
import { AuditLog } from "./pages/AuditLog.tsx";
import { Connections } from "./pages/Connections.tsx";
import { Dashboard } from "./pages/Dashboard.tsx";
import { Deployments } from "./pages/Deployments.tsx";
import { Devices } from "./pages/Devices.tsx";
import { Enter } from "./pages/Enter.tsx";
import { Members } from "./pages/Members.tsx";
import { Notifications } from "./pages/Notifications.tsx";
import { PointForm } from "./pages/PointForm.tsx";
import { RunDetail, Runs } from "./pages/Runs.tsx";
import { Runtimes } from "./pages/Runtimes.tsx";
import { Callback, SignIn } from "./pages/SignIn.tsx";
import { Settings } from "./pages/Settings.tsx";
import { Welcome } from "./pages/Welcome.tsx";
import { WorkflowForm } from "./pages/WorkflowForm.tsx";
import { Workflows } from "./pages/Workflows.tsx";
import { useServices } from "./services.ts";

/**
 * Keeps the screens behind sign-in. This is convenience only: the server checks every request
 * whatever the browser shows.
 */
function SignedIn() {
  const { auth } = useServices();
  const location = useLocation();
  const [token, setToken] = useState<string | null>();

  useEffect(() => {
    auth.token().then(setToken, () => setToken(null));
  }, [auth]);

  if (token === undefined) return <Loading label="Checking your sign-in" />;
  if (token === null) {
    const to = encodeURIComponent(location.pathname);
    return <Navigate to={`/sign-in?to=${to}`} replace />;
  }
  return <Outlet />;
}

export function App() {
  return (
    <Routes>
      <Route path="/sign-in" element={<SignIn />} />
      <Route path="/callback" element={<Callback />} />
      <Route element={<SignedIn />}>
        <Route path="/" element={<Enter />} />
        <Route path="/welcome" element={<Welcome />} />
        <Route path="/o/:org" element={<Enter />} />
        <Route path="/o/:org/p/:project" element={<Enter />} />
        <Route path="/o/:org/p/:project/e/:env" element={<Shell />}>
          <Route path="dashboard" element={<Dashboard />} />
          <Route path="connections" element={<Connections />} />
          <Route path="connections/new" element={<ConnectionForm />} />
          <Route path="connections/:connection" element={<ConnectionForm />} />
          <Route path="notifications" element={<Notifications />} />
          <Route path="notifications/new" element={<ConnectionForm channels />} />
          <Route path="notifications/:connection" element={<ConnectionForm channels />} />
          <Route path="devices" element={<Devices />} />
          <Route path="devices/new" element={<AssetForm />} />
          <Route path="devices/:asset" element={<AssetForm />} />
          <Route path="devices/:asset/points/new" element={<PointForm />} />
          <Route path="devices/:asset/points/:point" element={<PointForm />} />
          <Route path="workflows" element={<Workflows />} />
          <Route path="workflows/new" element={<WorkflowForm />} />
          <Route path="workflows/:workflow" element={<WorkflowForm />} />
          <Route path="deployments" element={<Deployments />} />
          <Route path="runtimes" element={<Runtimes />} />
          <Route path="members" element={<Members />} />
          <Route path="audit" element={<AuditLog />} />
          <Route path="settings" element={<Settings />} />
          <Route path="runs" element={<Runs />} />
          <Route path="runs/:execution" element={<RunDetail />} />
        </Route>
      </Route>
      <Route
        path="*"
        element={
          <main className="alone">
            <h1>Not found</h1>
            <Link to="/">Go to your projects</Link>
          </main>
        }
      />
    </Routes>
  );
}
