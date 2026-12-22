import { useMutation } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  Alert,
  Button,
  Card,
  Checkbox,
  Chip,
  EmptyState,
  ErrorText,
  Field,
  PageHeader,
  ui,
  cx,
  Table,
} from "../../components/ui";
import { formatCount } from "../../lib/format";
import { IndexerForm, type Prefill } from "./IndexerForm";
import { useIndexers } from "./queries";
import s from "./Indexers.module.css";

type Item = Schemas["InventoryItem"];

const REASON: Record<string, string> = {
  cardigann: "Prowlarr scrapes this site with its own definition. predatarr cannot.",
  native: "This is built into Prowlarr. predatarr cannot reach it.",
  rss: "A plain RSS feed, not a Newznab/Torznab API.",
};

/** What Prowlarr has, and what can move. Read-only: nothing is created until you add an indexer. */
export function ImportPage() {
  const existing = useIndexers();
  const [url, setUrl] = useState("");
  const [key, setKey] = useState("");
  const [http, setHttp] = useState(false);
  const [touched, setTouched] = useState(false);
  const [adding, setAdding] = useState<Prefill | null>(null);
  const urlError = !/^https?:\/\/[^\s/?#]+/i.test(url.trim())
    ? "Enter Prowlarr's address, e.g. http://prowlarr:9696."
    : /^http:/i.test(url.trim()) && !http
      ? "Plain HTTP needs “Allow plain HTTP” below."
      : undefined;
  const keyError = !key.trim() ? "Enter Prowlarr's API key (Settings → General)." : undefined;

  const list = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/prowlarr/inventory", {
          body: { url: url.trim(), api_key: key.trim(), allow_http: http },
        }),
      ),
    onSuccess: () => {
      setKey("");
      setTouched(false);
    },
  });
  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (!urlError && !keyError) list.mutate();
  }
  const taken = new Set((existing.data ?? []).map((i) => i.name.toLowerCase()));
  const data = list.data;

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Prowlarr import"
        description="See which of Prowlarr's indexers predatarr can take over. Prowlarr keeps the indexers' own keys to itself, so you enter each key when you add the indexer."
      />
      <Card aria-labelledby="prowlarr-connect-title">
        <form className={s.form} onSubmit={submit} noValidate>
          <h2 id="prowlarr-connect-title" className={cx(ui.cardTitle, ui.flush)}>
            Connect to Prowlarr
          </h2>
          <div className={s.two}>
            <Field label="Prowlarr address" error={touched ? urlError : undefined}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  type="url"
                  inputMode="url"
                  autoComplete="off"
                  spellCheck={false}
                  autoCapitalize="none"
                  placeholder="http://prowlarr:9696"
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Prowlarr API key"
              hint="Used for this one request and not stored."
              error={touched ? keyError : undefined}
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  name="prowlarr_api_key"
                  type="password"
                  autoComplete="new-password"
                  spellCheck={false}
                  autoCapitalize="none"
                  value={key}
                  onChange={(e) => setKey(e.target.value)}
                />
              )}
            </Field>
          </div>
          <Checkbox label="Allow plain HTTP" checked={http} onChange={setHttp} />
          {http && (
            <Alert tone="warn" icon="⚠">
              <span>
                Plain HTTP sends Prowlarr's API key unencrypted. Use it only on a trusted network.
              </span>
            </Alert>
          )}
          <ErrorText error={list.error} />
          <div className={ui.actions}>
            <Button type="submit" variant="primary" busy={list.isPending}>
              List Prowlarr's indexers
            </Button>
          </div>
        </form>
      </Card>
      {data && (
        <Card aria-labelledby="prowlarr-indexers-title">
          <div className={s.stack}>
            <h2 id="prowlarr-indexers-title" className={cx(ui.cardTitle, ui.flush)}>
              Prowlarr's indexers
            </h2>
            <p role="status">
              {formatCount(data.portable)} of {formatCount(data.items.length)} can move to
              predatarr.
              {data.blocked > 0
                ? ` ${formatCount(data.blocked)} cannot: keep Prowlarr for those, or find a Torznab source for them.`
                : ""}
            </p>
            {data.items.length === 0 ? (
              <EmptyState title="Prowlarr has no indexers" />
            ) : (
              <div className={ui.tableWrap}>
                <Table aria-label="Indexers in Prowlarr">
                  <thead>
                    <tr>
                      <th scope="col">Indexer</th>
                      <th scope="col">Protocol</th>
                      <th scope="col">Can move?</th>
                      <th scope="col">
                        <span className="visually-hidden">Action</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {data.items.map((i: Item) => {
                      const added = i.already_added || taken.has(i.name.toLowerCase());
                      return (
                        <tr key={`${i.implementation}-${i.name}`}>
                          <td>
                            {i.name}
                            {!i.enabled && (
                              <>
                                {" "}
                                <Chip tone="neutral">Off in Prowlarr</Chip>
                              </>
                            )}
                          </td>
                          <td>{i.protocol === "usenet" ? "Usenet" : "Torrent"}</td>
                          <td>
                            {i.portable ? (
                              <Chip tone="ok" icon="✓">
                                Yes
                              </Chip>
                            ) : (
                              <span>
                                <Chip tone="warn">No</Chip> {REASON[i.reason ?? "native"]}
                              </span>
                            )}
                          </td>
                          <td>
                            {i.portable &&
                              (added ? (
                                <Chip tone="neutral">Already added</Chip>
                              ) : (
                                <Button
                                  aria-label={`Add ${i.name}`}
                                  onClick={() =>
                                    setAdding({
                                      name: i.name,
                                      protocol: i.protocol === "usenet" ? "usenet" : "torrent",
                                      url: i.base_url ?? "",
                                      apiPath: i.api_path ?? "/api",
                                    })
                                  }
                                >
                                  Add
                                </Button>
                              ))}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </Table>
              </div>
            )}
          </div>
        </Card>
      )}
      {adding && (
        <IndexerForm
          key={adding.name}
          indexer={null}
          prefill={adding}
          open
          onOpenChange={(o) => !o && setAdding(null)}
        />
      )}
    </>
  );
}
