/**
 * An indexer's health, worded and coloured the same on the indexer list, the cache page and the
 * statistics page.
 */
import { Chip, RelTime } from "../../components/ui";
import { INDEXER_ERROR, indexerStatus, retryAt, type Indexer } from "./queries";

export function HealthChip({ ix }: { ix: Pick<Indexer, "enabled" | "state"> }) {
  const st = indexerStatus(ix);
  return (
    <Chip tone={st.tone} icon={st.icon}>
      {st.text}
    </Chip>
  );
}

/** Why calls to the indexer fail and when it is asked again; nothing while it works. */
export function HealthProblem({ ix }: { ix: Indexer }) {
  if (!ix.last_error) return null;
  const retry = retryAt(ix);
  return (
    <>
      {INDEXER_ERROR[ix.last_error] ?? ix.last_error}
      {retry ? (
        <>
          {" "}
          Retrying <RelTime at={retry} />.
        </>
      ) : (
        ix.state === "degraded" && " Retries with the next request."
      )}
    </>
  );
}
