import { Link, useNavigate, useSearchParams } from "react-router";
import { useInstances } from "../../api/queries";
import { InstanceState } from "../../components/InstanceControls";
import {
  Button,
  Card,
  EmptyState,
  ErrorState,
  PageHeader,
  RelTime,
  Skeleton,
  Skeletons,
  ui,
} from "../../components/ui";
import { plural } from "../../lib/format";
import { InstanceForm } from "./InstanceForm";
import { HELP } from "../../app/help";
import { KindMark } from "../../components/KindMark";
import { appName } from "../../lib/apps";

export function InstancesPage() {
  const instances = useInstances({ poll: true });
  const [params, setParams] = useSearchParams();
  // The URL holds the dialog, so the quick-jump "Add an instance" opens it on this page too.
  const adding = params.get("add") === "1";
  const navigate = useNavigate();

  const setOpen = (open: boolean) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (open) next.set("add", "1");
        else next.delete("add");
        return next;
      },
      { replace: true },
    );

  return (
    <>
      <PageHeader
        title="Instances"
        help={HELP.instances}
        description="The servers predatarr watches and hunts for: Radarr, Sonarr, Lidarr, Readarr, Chaptarr and Whisparr."
        actions={
          <Button variant="primary" onClick={() => setOpen(true)}>
            <span aria-hidden="true">+</span> Add instance
          </Button>
        }
      />
      {instances.isPending && (
        <Skeletons className={ui.list}>
          <Skeleton height="4.5rem" />
          <Skeleton height="4.5rem" />
        </Skeletons>
      )}
      {/* A failed poll keeps the list; only a first load that failed has nothing to show. */}
      {instances.isError && !instances.data && (
        <ErrorState error={instances.error} onRetry={() => void instances.refetch()} />
      )}
      {instances.data?.length === 0 && (
        <Card>
          <EmptyState
            title="No instances yet"
            action={
              <Button variant="primary" onClick={() => setOpen(true)}>
                Add an instance
              </Button>
            }
          >
            Add Radarr, Sonarr or another app with its URL and API key.
          </EmptyState>
        </Card>
      )}
      {instances.data && instances.data.length > 0 && (
        <ul className={ui.list}>
          {instances.data.map((inst) => (
            <li key={inst.id}>
              <Card className={ui.row}>
                <div className={ui.rowLead}>
                  <KindMark kind={inst.kind} />
                  <div className={ui.rowMain}>
                    <h2 className={ui.rowTitle}>
                      <Link to={`/instances/${inst.id}`}>{inst.name}</Link>
                    </h2>
                    <span className={ui.hint}>
                      {appName(inst.kind)}
                      {inst.version && ` ${inst.version}`} · {inst.base_url}
                    </span>
                  </div>
                </div>
                <div className={ui.rowMeta}>
                  <span className={ui.hint}>{plural(inst.items, "item")}</span>
                  <span className={ui.hint}>
                    synced <RelTime at={inst.last_sync.at} />
                  </span>
                  <InstanceState inst={inst} />
                </div>
              </Card>
            </li>
          ))}
        </ul>
      )}
      {adding && (
        <InstanceForm
          open={adding}
          onOpenChange={setOpen}
          onSaved={(inst) => void navigate(`/instances/${inst.id}`)}
        />
      )}
    </>
  );
}
