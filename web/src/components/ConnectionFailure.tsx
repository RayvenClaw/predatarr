import { connectionFix } from "../lib/format";
import { Alert, ui } from "./ui";

/**
 * A refused connection or a failed sync: what failed, in the *arr's words or ours, and what to try
 * for that cause. `code` is the failure code, when there is one, which picks the advice.
 */
export function ConnectionFailure({
  title = "Connection failed",
  text,
  code,
}: {
  title?: string;
  text: string;
  code?: string | null;
}) {
  const fix = connectionFix(code);
  return (
    <Alert tone="danger" icon="✕">
      <strong>{title}</strong>
      <span>{text}</span>
      {fix && <span className={ui.hint}>{fix}</span>}
    </Alert>
  );
}
