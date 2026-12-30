import { ConnectionFailure } from "../../components/ConnectionFailure";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys, useInstances, type Instance } from "../../api/queries";
import {
  InstanceAlerts,
  InstanceButtons,
  InstanceState,
  SyncProgress,
  SyncSummary,
} from "../../components/InstanceControls";
import {
  Alert,
  Button,
  Card,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  PageHeader,
  RelTime,
  ui,
  buttonClass,
  type Crumb,
} from "../../components/ui";
import { formatCount, formatDuration, plural, testErrorText } from "../../lib/format";
import { HuntStatusBlock } from "../../components/HuntStatus";
import { Tabs } from "../../components/Tabs";
import { AssignmentsTab } from "./AssignmentsTab";
import { BazarrCard } from "./BazarrCard";
import { DetachButton } from "./DetachButton";
import { QueueClientCard } from "./QueueClientCard";
import { HealthCard } from "./HealthCard";
import { GroupBlocksCard, SeriesIgnoresCard } from "./HoldsCard";
import { WebhookCard } from "./WebhookCard";
import { IndexersCard } from "./IndexersCard";
import { InstanceForm } from "./InstanceForm";
import s from "./Instances.module.css";
import { PreflightTab } from "./PreflightTab";
import { HELP } from "../../app/help";
import { appName, appOf, isMain, isMovies, isWorks } from "../../lib/apps";

// The largest tab: the Overview most visits stop at does not wait for its code. Prefetched like a
// page (scripts/prefetch-pages.ts).
const SettingsTab = lazy(() => import("./SettingsTab").then((m) => ({ default: m.SettingsTab })));

const TABS = ["overview", "assignments", "settings", "preflight"] as const;
const CRUMBS: Crumb[] = [{ label: "Instances", to: "/instances" }];
type Tab = (typeof TABS)[number];

/** What the latest connection action came to. */
type Outcome =
  | { kind: "connected" | "refused" | "note"; text: string; code?: string | null }
  | { kind: "error"; error: unknown };

/** Every exhausted item of the instance gets another chance at once, however large the library. */
function ResetExhausted({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const [note, setNote] = useState("");
  const change = inst.setup_change;
  const app = appName(inst.kind);
  const reset = async () => {
    const r = await unwrap(
      api.POST("/api/v1/instances/{id}/reset-exhausted", {
        params: { path: { id: inst.id } },
      }),
    );
    setNote(
      r.affected === 0
        ? "No item was given up on."
        : `Reset ${plural(r.affected, "given-up item")}.`,
    );
    // Hunt states, statuses and counts changed; the event stream says so too, when open.
    void qc.invalidateQueries({ queryKey: keys.items });
    void qc.invalidateQueries({ queryKey: keys.stats });
    void qc.invalidateQueries({ queryKey: keys.facets });
    void qc.invalidateQueries({ queryKey: keys.instances });
  };
  return (
    <div className={s.stack}>
      {change?.pending && change.given_up > 0 && (
        <Alert tone="info" icon="i">
          <strong>{app}&apos;s setup changed</strong>
          <span>
            A quality profile, custom format, indexer or download client changed{" "}
            <RelTime at={change.at} />. {plural(change.given_up, "item")} given up on may find a
            release now.
          </span>
          <div className={ui.actions}>
            <Confirm
              trigger={<Button size="sm">Re-arm {plural(change.given_up, "item")}</Button>}
              title={`Re-arm ${plural(change.given_up, "item")} of “${inst.name}”?`}
              description="Attempts and cooldown are cleared, and the next hunt cycles search for them again under the usual caps."
              confirmLabel="Re-arm"
              confirmVariant="primary"
              onOpen={() => setNote("")}
              onConfirm={reset}
            />
          </div>
        </Alert>
      )}
      <div className={ui.actions}>
        <Confirm
          trigger={<Button size="sm">Reset given-up items</Button>}
          title={`Reset given-up items of “${inst.name}”?`}
          description="Every item that used up its search attempts, and every upgrade loop, gets a fresh start: attempts and cooldown are cleared, and the next hunt cycles search for them again under the usual caps."
          confirmLabel="Reset given-up items"
          confirmVariant="primary"
          onOpen={() => setNote("")}
          onConfirm={reset}
        />
      </div>
      <p role="status" className={note ? ui.hint : "visually-hidden"}>
        {note}
      </p>
    </div>
  );
}

function Overview({ inst, onEdit }: { inst: Instance; onEdit: () => void }) {
  const qc = useQueryClient();
  const navigate = useNavigate();
  // One result for the connection actions, the latest to arrive: an older action's error must
  // not sit under a later success. Starting an action clears it.
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const test = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/instances/{id}/test", { params: { path: { id: inst.id } } })),
    onMutate: () => setOutcome(null),
    onSuccess: (r) => {
      setOutcome(
        r.ok
          ? { kind: "connected", text: `Connected${r.version ? ` · version ${r.version}` : ""}` }
          : { kind: "refused", text: r.message ?? testErrorText(r.code), code: r.code },
      );
      void qc.invalidateQueries({ queryKey: keys.instances });
    },
    onError: (error) => setOutcome({ kind: "error", error }),
  });
  const enable = useMutation({
    mutationFn: (enabled: boolean) =>
      unwrap(
        api.PATCH("/api/v1/instances/{id}", {
          params: { path: { id: inst.id } },
          body: { enabled },
        }),
      ),
    onMutate: () => setOutcome(null),
    onSuccess: (_, enabled) => {
      setOutcome({ kind: "note", text: `${inst.name} ${enabled ? "enabled" : "disabled"}.` });
      void qc.invalidateQueries({ queryKey: keys.instances });
    },
    onError: (error) => setOutcome({ kind: "error", error }),
  });
  const report = inst.last_sync.report;
  const shown = outcome !== null && outcome.kind !== "error";

  return (
    <div className={s.overview}>
      <Card>
        <h2 className={ui.cardTitle}>Status</h2>
        <div className={s.stack}>
          <InstanceAlerts inst={inst} />
          <SyncProgress inst={inst} />
          <dl className={s.facts}>
            <dt>Kind</dt>
            <dd>{appName(inst.kind)}</dd>
            <dt>Version</dt>
            <dd>{inst.version ?? "unknown"}</dd>
            <dt>URL</dt>
            <dd className={s.url}>
              {inst.base_url}
              {inst.allow_http && (
                <>
                  {" "}
                  <Chip tone="warn" icon="⚠">
                    Plain HTTP allowed
                  </Chip>
                </>
              )}
            </dd>
            <dt>API key</dt>
            <dd>{inst.api_key_set ? "Stored (never shown)" : "missing"}</dd>
            <dt>Items</dt>
            <dd>
              {formatCount(inst.items)}
              {inst.items > 0 && (
                <>
                  {" · "}
                  <Link to={`/findings?instance=${inst.id}`}>Show its findings</Link>
                </>
              )}
            </dd>
            <dt>Enabled</dt>
            <dd>{inst.enabled ? "yes" : "no"}</dd>
          </dl>
          <SyncSummary inst={inst} />
          <InstanceButtons inst={inst} />
        </div>
      </Card>

      <Card>
        <h2 className={ui.cardTitle}>Hunting</h2>
        <div className={s.stack}>
          <HuntStatusBlock inst={inst} />
          <ResetExhausted inst={inst} />
        </div>
      </Card>

      <Card>
        <h2 className={ui.cardTitle}>Last sync report</h2>
        {report ? (
          <dl className={s.facts}>
            <dt>Finished</dt>
            <dd>
              <RelTime at={inst.last_sync.at} />
            </dd>
            <dt>Items</dt>
            <dd>{formatCount(report.items)}</dd>
            <dt>Unreadable records</dt>
            <dd>{formatCount(report.skipped)}</dd>
            {!isWorks(inst.kind) && (
              <>
                <dt>Subtitle files</dt>
                <dd>
                  {formatCount(report.extras_fetched)} fetched, {formatCount(report.extras_failed)}{" "}
                  failed
                </dd>
              </>
            )}
            {!isMovies(inst.kind) && (
              <>
                <dt>Failed {appOf(inst.kind).titles}</dt>
                <dd>{formatCount(report.failed_series)}</dd>
              </>
            )}
            <dt>Duration</dt>
            <dd>{formatDuration(Math.max(1, Math.round(report.duration_ms / 1000)))}</dd>
            <dt>{appName(inst.kind)} version</dt>
            <dd>{report.version}</dd>
          </dl>
        ) : (
          <p className={ui.hint}>No successful sync yet.</p>
        )}
      </Card>

      {isMain(inst.kind) && <BazarrCard inst={inst} />}

      <WebhookCard inst={inst} />

      <QueueClientCard inst={inst} />

      <HealthCard inst={inst} />

      <IndexersCard inst={inst} />

      <GroupBlocksCard inst={inst} />

      {!isMovies(inst.kind) && <SeriesIgnoresCard inst={inst} />}

      <Card>
        <h2 className={ui.cardTitle}>Connection</h2>
        <div className={s.stack}>
          <div className={ui.actions}>
            <Button size="sm" onClick={onEdit}>
              Edit connection
            </Button>
            <Button size="sm" busy={test.isPending} onClick={() => test.mutate()}>
              Test connection
            </Button>
            <Button size="sm" busy={enable.isPending} onClick={() => enable.mutate(!inst.enabled)}>
              {inst.enabled ? "Disable instance" : "Enable instance"}
            </Button>
          </div>
          {/* What takes predatarr out of the *arr or the instance out of predatarr: a row apart. */}
          <div className={ui.actions}>
            <DetachButton inst={inst} />
            <Confirm
              trigger={
                <Button size="sm" variant="danger">
                  Delete instance
                </Button>
              }
              title={`Delete “${inst.name}”?`}
              description="This removes the instance, its findings and its assignments from predatarr. What predatarr wrote into the *arr stays there: its webhook, language formats, delay profile and indexer entries. Detach first to take them back."
              confirmLabel="Delete instance"
              onConfirm={async () => {
                await unwrap(
                  api.DELETE("/api/v1/instances/{id}", { params: { path: { id: inst.id } } }),
                );
                qc.removeQueries({ queryKey: keys.items });
                // Its findings leave the nav badge, the dashboard and the targets' usage.
                void qc.invalidateQueries({ queryKey: keys.stats });
                void qc.invalidateQueries({ queryKey: keys.facets });
                void qc.invalidateQueries({ queryKey: keys.targets });
                await qc.invalidateQueries({ queryKey: keys.instances });
                // Replace: Back must not return to the deleted instance's address.
                void navigate("/instances", { replace: true });
              }}
            />
          </div>
          {/* Always rendered, so the live region exists before its first message; hidden while
              empty so it adds no gap under the buttons. */}
          <div role="status" className={shown ? undefined : "visually-hidden"}>
            {outcome?.kind === "connected" && (
              <Chip tone="ok" icon="✓">
                {outcome.text}
              </Chip>
            )}
            {outcome?.kind === "note" && <span className={ui.hint}>{outcome.text}</span>}
            {outcome?.kind === "refused" && (
              <ConnectionFailure text={outcome.text} code={outcome.code} />
            )}
          </div>
          <ErrorText error={outcome?.kind === "error" ? outcome.error : null} />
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
  // The URL holds the dialog, so "Update the API key" links open it on this page too.
  const editOpen = params.get("edit") === "1";
  const tab: Tab = TABS.find((t) => t === params.get("tab")) ?? "overview";

  if (instances.isPending) return <Loading />;
  // A failed background poll keeps the page; only a first load that failed has nothing to show.
  if (instances.isError && !instances.data)
    return (
      <>
        <PageHeader crumbs={CRUMBS} title="Instance" />
        <ErrorState error={instances.error} onRetry={() => void instances.refetch()} />
      </>
    );
  if (!inst)
    return (
      <>
        <PageHeader crumbs={CRUMBS} title="Instance not found" />
        <Card>
          <EmptyState
            title="No instance has this address"
            action={
              <Link className={buttonClass()} to="/instances">
                All instances
              </Link>
            }
          >
            It may have been deleted.
          </EmptyState>
        </Card>
      </>
    );

  const setEditOpen = (open: boolean) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (open) next.set("edit", "1");
        else next.delete("edit");
        return next;
      },
      { replace: true },
    );

  return (
    <>
      <PageHeader
        crumbs={CRUMBS}
        title={inst.name}
        help={HELP.instance}
        description={`${appName(inst.kind)} · ${inst.base_url}`}
        actions={<InstanceState inst={inst} />}
      />
      {/* One instance's drafts and results must not carry over to the next one. */}
      <Tabs
        key={inst.id}
        label="Instance sections"
        value={tab}
        onChange={(v) => {
          const next = new URLSearchParams(params);
          if (v === "overview") next.delete("tab");
          else next.set("tab", v);
          setParams(next, { replace: true });
        }}
        panelClassName={s.tabPanel}
        tabs={[
          {
            value: "overview",
            label: "Overview",
            panel: <Overview inst={inst} onEdit={() => setEditOpen(true)} />,
          },
          // Kept mounted while hidden, so switching tabs keeps unsaved edits.
          {
            value: "assignments",
            label: "Assignments",
            panel: <AssignmentsTab inst={inst} />,
            keepMounted: true,
          },
          {
            value: "settings",
            label: "Settings",
            panel: (
              <Suspense fallback={<Loading />}>
                <SettingsTab inst={inst} />
              </Suspense>
            ),
            keepMounted: true,
          },
          { value: "preflight", label: "Preflight", panel: <PreflightTab inst={inst} /> },
        ]}
      />
      {editOpen && <InstanceForm instance={inst} open={editOpen} onOpenChange={setEditOpen} />}
    </>
  );
}
