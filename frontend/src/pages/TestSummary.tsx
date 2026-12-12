import { Badge } from "../components/ui.tsx";
import type { TestResult } from "../lib/connections.ts";

/** A failed test is a successful request: the result says what failed. */
export function TestSummary({ result }: { result: TestResult }) {
  return (
    <div className="test-result">
      <Badge tone={result.ok ? "ok" : "danger"}>{result.ok ? "It works" : "Failed"}</Badge>
      <span>
        {result.ok
          ? `The target answered in ${result.latency_ms} ms.`
          : `${result.message ?? "The target did not answer well."} (${result.error_class}` +
            `${result.status ? `, status ${result.status}` : ""})`}
      </span>
    </div>
  );
}
