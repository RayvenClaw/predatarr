/** The dialog that adds an NZB of your own: a file, pasted text or an address (spec nzb-library.md). */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useNavigate } from "react-router";
import { api, unwrap } from "../../api/client";
import { Button, Checkbox, ErrorText, Field, Modal, Select, ui } from "../../components/ui";
import { formatBytes } from "../../lib/format";
import { keepOnServer } from "./keep";
import { NZB_LIBRARY_KEY } from "./model";
import s from "./NzbLibrary.module.css";
import { NZB_MAX_BYTES, readNzbFile, type Own } from "./ownNzb";

type Source = "file" | "text" | "address";

const SOURCES: { value: Source; label: string }[] = [
  { value: "file", label: "File" },
  { value: "text", label: "Pasted text" },
  { value: "address", label: "Address" },
];

export default function OwnNzbDialog({
  dropped,
  onClose,
}: {
  /** A file that was dropped on the page: it is added at once. */
  dropped?: File;
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const [source, setSource] = useState<Source>("file");
  const [file, setFile] = useState<Own | null>(null);
  const [text, setText] = useState("");
  const [url, setUrl] = useState("");
  const [proxy, setProxy] = useState("");
  const [name, setName] = useState("");
  const [keep, setKeep] = useState(true);
  const [readError, setReadError] = useState<string | null>(null);
  const proxies = useQuery({
    queryKey: ["proxies"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/proxies", { signal })),
    enabled: source === "address",
  });

  const queryClient = useQueryClient();
  const add = useMutation({
    mutationFn: async (body: { text?: string; url?: string; proxy?: number; name?: string }) => {
      const entry = await unwrap(api.POST("/api/v1/nzb-library/own", { body }));
      if (keep) await keepOnServer(entry);
      return entry;
    },
    // Also after a failure: the entry may be saved although its download was refused.
    onSettled: () => queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY }),
    onSuccess: (entry) => {
      onClose();
      void navigate(`/nzb-library?folder=${entry.folder_id}`);
    },
  });
  const typedName = name.trim() || undefined;
  const send = () => {
    if (source === "file" && file) {
      add.mutate({ text: file.text, name: typedName ?? (file.name || undefined) });
    } else if (source === "text") add.mutate({ text, name: typedName });
    else if (source === "address") {
      add.mutate({ url: url.trim(), proxy: proxy ? Number(proxy) : undefined, name: typedName });
    }
  };
  const ready =
    (source === "file" && file !== null) ||
    (source === "text" && text.trim() !== "") ||
    (source === "address" && url.trim() !== "");

  const choose = async (f: File) => {
    setReadError(null);
    const read = await readNzbFile(f);
    if (typeof read === "string") {
      setFile(null);
      setReadError(read);
      return null;
    }
    setFile(read);
    return read;
  };
  // A dropped file is added at once; one that cannot be read leaves the dialog open with the reason,
  // and the next file dropped on the page while it is open is taken the same way.
  const started = useRef<File | null>(null);
  useEffect(() => {
    if (!dropped || started.current === dropped) return;
    started.current = dropped;
    setSource("file");
    setReadError(null);
    void readNzbFile(dropped).then((read) => {
      if (typeof read === "string") {
        setFile(null);
        setReadError(read);
      } else {
        setFile(read);
        add.mutate({ text: read.text, name: read.name || undefined });
      }
    });
  }, [dropped, add]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (ready && !add.isPending) send();
  };
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title="Add your own NZB"
      description="It is saved to the NZB library, where you watch it once it is on this server."
      busy={add.isPending}
      dirty={text !== "" || url !== "" || file !== null}
      footer={
        <>
          <Button disabled={add.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            type="submit"
            form="own-nzb"
            busy={add.isPending}
            disabled={!ready}
          >
            Add
          </Button>
        </>
      }
    >
      <form id="own-nzb" className={s.ownForm} onSubmit={submit}>
        <Field label="Where it is">
          {(p) => (
            <Select {...p} value={source} onChange={(e) => setSource(e.target.value as Source)}>
              {SOURCES.map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
            </Select>
          )}
        </Field>
        {source === "file" && (
          <Field
            label="NZB file"
            hint={`At most ${formatBytes(NZB_MAX_BYTES)}. You can also drop the file on the search or the NZB library page.`}
            error={readError}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="file"
                accept=".nzb,application/x-nzb,text/xml,application/xml"
                onChange={(e) => {
                  const f = e.target.files?.[0];
                  if (f) void choose(f);
                }}
              />
            )}
          </Field>
        )}
        {source === "text" && (
          <Field label="NZB text" hint="Paste the contents of the .nzb file.">
            {(p) => (
              <textarea
                {...p}
                className={ui.input}
                rows={8}
                spellCheck={false}
                autoCapitalize="none"
                value={text}
                onChange={(e) => setText(e.target.value)}
              />
            )}
          </Field>
        )}
        {source === "address" && (
          <>
            <Field
              label="Address"
              hint="An https address that serves an NZB. It must lead to a public address."
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  type="url"
                  inputMode="url"
                  autoComplete="off"
                  placeholder="https://"
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                />
              )}
            </Field>
            {(proxies.data?.length ?? 0) > 0 && (
              <Field label="Proxy" hint="Fetch it through one of your saved proxies.">
                {(p) => (
                  <Select {...p} value={proxy} onChange={(e) => setProxy(e.target.value)}>
                    <option value="">No proxy</option>
                    {proxies.data?.map((x) => (
                      <option key={x.id} value={String(x.id)}>
                        {x.name}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
            )}
          </>
        )}
        <Field label="Name" hint="Optional. Without one, the first file's name in the NZB is used.">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              maxLength={255}
              autoComplete="off"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Checkbox
          label="Download it to this server"
          hint="Everything it lists, from your Usenet providers. Without this only the NZB is saved."
          checked={keep}
          onChange={setKeep}
        />
        <ErrorText error={add.error} />
      </form>
    </Modal>
  );
}
