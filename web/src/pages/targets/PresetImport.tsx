/** Import a target preset: pick a file, see what it holds, then create the targets. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { keys } from "../../api/queries";
import { buttonClass, Button, ErrorText, Field, Modal, ui, cx } from "../../components/ui";
import { MAX_FILE_BYTES, parsePreset, type PresetFile } from "./presets";

type Result = Schemas["ImportOut"];

export function PresetImport({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [fileName, setFileName] = useState("");
  const [file, setFile] = useState<PresetFile>();
  const [problem, setProblem] = useState<string>();
  const [result, setResult] = useState<Result>();
  const send = useMutation({
    mutationFn: (body: PresetFile) => unwrap(api.POST("/api/v1/targets/import", { body })),
    onSuccess: (r) => {
      setResult(r);
      if (r.imported) void qc.invalidateQueries({ queryKey: keys.targets });
    },
  });

  async function pick(f: File | undefined) {
    setResult(undefined);
    setFile(undefined);
    send.reset();
    setFileName(f?.name ?? "");
    setProblem(undefined);
    if (!f) return;
    if (f.size > MAX_FILE_BYTES) {
      setProblem("The file is over 64 KiB, more than a preset can be.");
      return;
    }
    const read = parsePreset(await f.text());
    if ("error" in read) setProblem(read.error);
    else setFile(read.file);
  }

  const done = result?.imported === true;
  return (
    <Modal
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Import targets"
      description="A preset holds target definitions only: no instance, key or assignment. Targets whose name is taken are saved under a free one, and none is assigned to an instance."
      busy={send.isPending}
      footer={
        done ? (
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        ) : (
          <>
            <Button disabled={send.isPending} onClick={onClose}>
              Cancel
            </Button>
            <Button
              variant="primary"
              busy={send.isPending}
              disabled={!file}
              onClick={() => file && send.mutate(file)}
            >
              {file
                ? `Import ${file.targets.length} target${file.targets.length === 1 ? "" : "s"}`
                : "Import"}
            </Button>
          </>
        )
      }
    >
      <Field
        label="Preset file"
        hint="A .json file exported from predatarr, up to 64 KiB."
        error={problem}
      >
        {(p) => (
          <div>
            <input
              {...p}
              className="visually-hidden"
              type="file"
              accept="application/json,.json"
              data-autofocus
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = "";
                void pick(f);
              }}
            />
            <label htmlFor={p.id} className={cx(buttonClass())}>
              Choose file…
            </label>{" "}
            {fileName && <span>{fileName}</span>}
          </div>
        )}
      </Field>
      {file && !result && (
        <ul aria-label="In the file" className={ui.hint}>
          {file.targets.map((t, i) => (
            <li key={i}>
              {t.name} — {t.accept.length} alternative{t.accept.length === 1 ? "" : "s"}
            </li>
          ))}
        </ul>
      )}
      {result && (
        <div role="status">
          <p>
            {result.imported
              ? "Imported. Assign them to an instance under its Assignments."
              : "Nothing was imported: fix the entries below in the file, or edit it."}
          </p>
          <ul aria-label="Result">
            {result.targets.map((t, i) => (
              <li key={i}>
                {t.id ? <Link to={`/targets/${t.id}`}>{t.saved_as ?? t.name}</Link> : t.name}
                {t.saved_as && ` (the name “${t.name}” was taken)`}
                {t.error && ` — ${t.error}`}
              </li>
            ))}
          </ul>
        </div>
      )}
      <ErrorText error={send.error} />
    </Modal>
  );
}
