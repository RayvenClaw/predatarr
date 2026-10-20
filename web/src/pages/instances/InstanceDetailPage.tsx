import * as Tabs from "@radix-ui/react-tabs";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { api, NO_BODY, unwrap } from "../../api/client";
import { keys, useInstances, type Instance } from "../../api/queries";
import {
  InstanceAlerts,
  InstanceButtons,
  InstanceState,
  SyncProgress,
  SyncSummary,
} from "../../components/InstanceControls";
import {
  Button,
  Card,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  PageHeader,
  ui,
  buttonClass,
} from "../../components/ui";
import { formatCount, formatDateTime, formatDuration } from "../../lib/format";
import { HuntStatusBlock } from "../../components/HuntStatus";
import { AssignmentsTab } from "./AssignmentsTab";
import { BazarrCard } from "./BazarrCard";
import { IndexersCard } from "./IndexersCard";
import { InstanceForm } from "./InstanceForm";
import s from "./Instances.module.css";
import { PreflightTab } from "./PreflightTab";
import { SettingsTab } from "./SettingsTab";

const TABS = ["overview", "assignments", "settings", "preflight"] as const;
type Tab = (typeof TABS)[number];

function Overview({ inst, onEdit }: { inst: Instance; onEdit: () => void }) {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const test = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/instances/{id}/test", { params: { path: { id: inst.id } }, ...NO_BODY }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.instances }),
  });
  const enable = useMutation({
    mutationFn: (enabled: boolean) =>
      unwrap(
        api.PATCH("/api/v1/instances/{id}", {
          params: { path: { id: inst.id } },
          body: { enabled },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.instances }),
  });
  const report = inst.last_sync.report;

  return (
    <div className={s.overview}>
      <Card>
        <h3 className={ui.cardTitle}>Status</h3>
        <div className={s.stack}>
          <InstanceAlerts inst={inst} />
          <SyncProgress inst={inst} />
          <dl className={s.facts}>
            <dt>Kind</dt>
            <dd>{inst.kind === "radarr" ? "Radarr" : "Sonarr"}</dd>
            <dt>Version</dt>
            <dd>{inst.version ?? "unknown"}</dd>
            <dt>URL</dt>
            <dd className={s.url}>
              {inst.base_url}
              {inst.allow_http && (
                <>
                  {" "}
                  <Chip tone="warn" icon="⚠">
                    plain HTTP allowed
                  </Chip>
                </>
              )}
            </dd>
            <dt>API key</dt>
            <dd>{inst.api_key_set ? "stored (write-only)" : "missing"}</dd>
            <dt>Items</dt>
            <dd>{formatCount(inst.items)}</dd>
            <dt>Enabled</dt>
            <dd>{inst.enabled ? "yes" : "no"}</dd>
          </dl>
          <SyncSummary inst={inst} />
          <InstanceButtons inst={inst} />
        </div>
      </Card>

      <Card>
        <h3 className={ui.cardTitle}>Hunting</h3>
        <HuntStatusBlock inst={inst} />
      </Card>

      <Card>
        <h3 className={ui.cardTitle}>Last sync report</h3>
        {report ? (
          <dl className={s.facts}>
            <dt>Finished</dt>
            <dd>{formatDateTime(inst.last_sync.at)}</dd>
            <dt>Items</dt>
            <dd>{formatCount(report.items)}</dd>
            <dt>Skipped records</dt>
            <dd>{formatCount(report.skipped)}</dd>
            <dt>Subtitle files</dt>
            <dd>
              {formatCount(report.extras_fetched)} fetched, {formatCount(report.extras_failed)}{" "}
              failed
            </dd>
            {inst.kind === "sonarr" && (
              <>
                <dt>Failed series</dt>
                <dd>{formatCount(report.failed_series)}</dd>
              </>
            )}
            <dt>Duration</dt>
            <dd>{formatDuration(Math.max(1, Math.round(report.duration_ms / 1000)))}</dd>
            <dt>*arr version</dt>
            <dd>{report.version}</dd>
          </dl>
        ) : (
          <p className={ui.muted}>No successful sync yet.</p>
        )}
      </Card>

      <BazarrCard inst={inst} />

      <IndexersCard inst={inst} />

      <Card>
        <h3 className={ui.cardTitle}>Connection</h3>
        <div className={s.stack}>
          <div className={ui.actions}>
            <Button onClick={onEdit}>Edit connection</Button>
            <Button busy={test.isPending} onClick={() => test.mutate()}>
              Test connection
            </Button>
            <Button busy={enable.isPending} onClick={() => enable.mutate(!inst.enabled)}>
              {inst.enabled ? "Disable" : "Enable"}
            </Button>
            <Confirm
              trigger={<Button variant="danger">Delete</Button>}
              title={`Delete ${inst.name}?`}
              description="This removes the instance, its findings and its assignments from predatarr. Nothing changes in the *arr."
              confirmLabel="Delete instance"
              onConfirm={async () => {
                await unwrap(
                  api.DELETE("/api/v1/instances/{id}", { params: { path: { id: inst.id } } }),
                );
                qc.removeQueries({ queryKey: keys.items });
                await qc.invalidateQueries({ queryKey: keys.instances });
                void navigate("/instances");
              }}
            />
          </div>
          <div aria-live="polite">
            {test.data?.ok && (
              <Chip tone="ok" icon="✓">
                Connected{test.data.version ? ` · version ${test.data.version}` : ""}
              </Chip>
            )}
            {test.data && !test.data.ok && (
              <p className={ui.errorText}>{test.data.message ?? "The connection test failed."}</p>
            )}
          </div>
          <ErrorText error={test.error ?? enable.error} />
        </div>
      </Card>
    </div>
  );
}

export function InstanceDetailPage() {
  const { id } = useParams();
  const [params, setParams] = useSearchParams();
  const instances = useInstances({ poll: true });
  const inst = instances.data?.find((i) => String(i.id) === id);
  const [editOpen, setEditOpen] = useState(params.get("edit") === "1");
  const tab: Tab = TABS.find((t) => t === params.get("tab")) ?? "overview";

  if (instances.isPending) return <Loading />;
  if (instances.isError)
    return <ErrorState error={instances.error} onRetry={() => void instances.refetch()} />;
  if (!inst)
    return (
      <Card>
        <EmptyState
          title="Instance not found"
          action={
            <Link className={buttonClass()} to="/instances">
              All instances
            </Link>
          }
        />
      </Card>
    );

  const closeEdit = (open: boolean) => {
    setEditOpen(open);
    if (!open && params.has("edit")) {
      const next = new URLSearchParams(params);
      next.delete("edit");
      setParams(next, { replace: true });
    }
  };

  return (
    <>
      <PageHeader
        crumb={<Link to="/instances">← Instances</Link>}
        title={inst.name}
        description={`${inst.kind === "radarr" ? "Radarr" : "Sonarr"} · ${inst.base_url}`}
        actions={<InstanceState inst={inst} />}
      />
      <Tabs.Root
        value={tab}
        onValueChange={(v) => {
          const next = new URLSearchParams(params);
          if (v === "overview") next.delete("tab");
          else next.set("tab", v);
          setParams(next, { replace: true });
        }}
      >
        <Tabs.List className={ui.tabs} aria-label="Instance sections">
          <Tabs.Trigger className={ui.tab} value="overview">
            Overview
          </Tabs.Trigger>
          <Tabs.Trigger className={ui.tab} value="assignments">
            Assignments
          </Tabs.Trigger>
          <Tabs.Trigger className={ui.tab} value="settings">
            Settings
          </Tabs.Trigger>
          <Tabs.Trigger className={ui.tab} value="preflight">
            Preflight
          </Tabs.Trigger>
        </Tabs.List>
        <Tabs.Content value="overview" className={s.tabPanel}>
          <Overview inst={inst} onEdit={() => setEditOpen(true)} />
        </Tabs.Content>
        <Tabs.Content value="assignments" className={s.tabPanel}>
          <AssignmentsTab inst={inst} />
        </Tabs.Content>
        <Tabs.Content value="settings" className={s.tabPanel}>
          <SettingsTab inst={inst} />
        </Tabs.Content>
        <Tabs.Content value="preflight" className={s.tabPanel}>
          <PreflightTab inst={inst} />
        </Tabs.Content>
      </Tabs.Root>
      {editOpen && <InstanceForm instance={inst} open={editOpen} onOpenChange={closeEdit} />}
    </>
  );
}
