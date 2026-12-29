/** The dialogs of the NZB Library page: a name, a place, an icon, a poster. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type ChangeEvent, type DragEvent, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
import { SearchBox } from "../../components/SearchBox";
import { Button, buttonClass, cx, ErrorText, Field, Loading, Modal, ui } from "../../components/ui";
import { plural } from "../../lib/format";
import { takes } from "./dnd";
import { FolderIcon, useIconLibrary } from "./FolderIcon";
import { fitted, hex, IMAGE_TYPES, posterFrom, setPoster } from "./image";
import {
  childrenOf,
  MAX_DEPTH,
  NAME_MAX,
  NZB_LIBRARY_KEY,
  pathTo,
  type Dragged,
  type NzbEntry,
  type NzbFolder,
} from "./model";
import s from "./NzbLibrary.module.css";
import { posterUrl } from "./Poster";

/** Icons a search shows at once: past that, more words beat more scrolling. */
const ICONS_SHOWN = 96;

/** Asks for a name; `save` gets it trimmed. */
export function NameDialog({
  title,
  label = "Name",
  initial = "",
  action = "Save name",
  save,
  onClose,
}: {
  title: string;
  label?: string;
  initial?: string;
  action?: string;
  save: (name: string) => Promise<unknown>;
  onClose: () => void;
}) {
  const [name, setName] = useState(initial);
  const text = name.trim();
  // Characters as the server counts them (code points): an emoji is two UTF-16 units, so
  // `maxLength` and `.length` would refuse names the server takes.
  const tooLong = [...text].length > NAME_MAX;
  const error = !text
    ? "Enter a name."
    : tooLong
      ? `Use at most ${NAME_MAX} characters.`
      : undefined;
  const formId = useId();
  const run = useMutation({ mutationFn: () => save(text), onSuccess: onClose });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!error && !run.isPending) run.mutate();
  };
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title={title}
      dirty={name !== initial}
      busy={run.isPending}
      footer={
        <>
          <Button disabled={run.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="submit"
            form={formId}
            variant="primary"
            busy={run.isPending}
            disabled={error !== undefined}
          >
            {action}
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit}>
        {/* An empty new name is not a mistake yet: the disabled button says enough until the
            user has typed. */}
        <Field label={label} error={!text && name === initial ? undefined : error}>
          {(props) => (
            <input
              {...props}
              className={ui.input}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        {run.error && <ErrorText error={run.error} />}
      </form>
    </Modal>
  );
}

/** The folders in tree order, for a list. */
function outline(folders: NzbFolder[], parent: number | null = null): NzbFolder[] {
  return childrenOf(folders, parent).flatMap((f) => [f, ...outline(folders, f.id)]);
}

/**
 * Moving without dragging: for a keyboard, a touch screen, and a folder far down a long list. A folder
 * that cannot take all of `what` is there but cannot be chosen, so the tree reads as it is.
 */
export function MoveDialog({
  title,
  what,
  folders,
  move,
  create,
  onClose,
}: {
  title: string;
  what: Dragged;
  folders: NzbFolder[];
  move: (target: number | null) => Promise<unknown>;
  /** Makes a folder and answers with its id. */
  create: (name: string, parent: number | null) => Promise<number>;
  onClose: () => void;
}) {
  // `undefined`: nothing chosen yet.
  const [target, setTarget] = useState<number | null>();
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");
  const group = useId();
  const run = useMutation({ mutationFn: (to: number | null) => move(to), onSuccess: onClose });
  const inside = target === undefined ? null : target;
  const make = useMutation({
    mutationFn: () => create(name.trim(), inside),
    onSuccess: (id) => {
      setNaming(false);
      setName("");
      setTarget(id);
    },
  });
  const busy = run.isPending || make.isPending;
  const deep = inside !== null && pathTo(folders, inside).length >= MAX_DEPTH;
  const makeIt = (e: FormEvent) => {
    e.preventDefault();
    if (name.trim() && !busy) make.mutate();
  };
  const place = (id: number | null, label: string, level: number, icon?: NzbFolder) => (
    <label
      key={id ?? "top"}
      className={s.place}
      style={{ paddingInlineStart: `${level * 1.25}rem` }}
    >
      <input
        type="radio"
        name={group}
        checked={target === id}
        disabled={busy || !takes(folders, what, id)}
        onChange={() => setTarget(id)}
      />
      {icon && <FolderIcon folder={icon} />}
      <span className={s.placeName}>{label}</span>
    </label>
  );
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title={title}
      busy={busy}
      footer={
        <>
          <Button disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            busy={run.isPending}
            disabled={busy || target === undefined || !takes(folders, what, target)}
            onClick={() => target !== undefined && run.mutate(target)}
          >
            Move here
          </Button>
        </>
      }
    >
      <div className={s.places} role="radiogroup" aria-label="Move to">
        {what.entries.length === 0 && place(null, "Library (top level)", 0)}
        {outline(folders).map((f) => place(f.id, f.name, pathTo(folders, f.id).length - 1, f))}
      </div>
      {naming ? (
        <form className={s.newPlace} onSubmit={makeIt}>
          <Field
            label={`New folder in ${folders.find((f) => f.id === inside)?.name ?? "the library"}`}
          >
            {(props) => (
              <input
                {...props}
                className={ui.input}
                value={name}
                autoComplete="off"
                maxLength={NAME_MAX}
                autoFocus
                onChange={(e) => setName(e.target.value)}
              />
            )}
          </Field>
          <Button type="submit" busy={make.isPending} disabled={busy || !name.trim()}>
            Create
          </Button>
        </form>
      ) : (
        <div>
          <Button
            size="sm"
            disabled={busy || deep}
            title={deep ? `Folders go ${MAX_DEPTH} levels deep at most` : undefined}
            onClick={() => setNaming(true)}
          >
            New folder here
          </Button>
        </div>
      )}
      {(run.error ?? make.error) && <ErrorText error={run.error ?? make.error} />}
    </Modal>
  );
}

/** Shows an entry's poster large, takes a new one from a file, or removes it. */
export function PosterDialog({ entry, onClose }: { entry: NzbEntry; onClose: () => void }) {
  const queryClient = useQueryClient();
  const [dropping, setDropping] = useState(false);
  const fileId = useId();
  const src = posterUrl(entry);
  const change = useMutation({
    mutationFn: async (file: File | null) => {
      if (file) await setPoster(entry.id, await posterFrom(file));
      else {
        const params = { path: { id: entry.id } };
        await unwrap(api.DELETE("/api/v1/nzb-library/{id}/poster", { params }));
      }
    },
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
      onClose();
    },
  });
  const pick = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (file) change.mutate(file);
  };
  const over = (e: DragEvent) => {
    e.preventDefault();
    setDropping(true);
  };
  const drop = (e: DragEvent) => {
    e.preventDefault();
    setDropping(false);
    const file = e.dataTransfer.files[0];
    if (file && !change.isPending) change.mutate(file);
  };
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title="Poster"
      description={entry.name}
      busy={change.isPending}
      footer={
        <>
          {src && (
            <Button
              className={s.posterRemove}
              disabled={change.isPending}
              onClick={() => change.mutate(null)}
            >
              Remove poster
            </Button>
          )}
          <Button disabled={change.isPending} onClick={onClose}>
            Close
          </Button>
          <label className={cx(buttonClass(), s.upload)} htmlFor={fileId}>
            {src ? "Replace image" : "Upload image"}
            <input
              id={fileId}
              className="visually-hidden"
              type="file"
              accept={IMAGE_TYPES}
              disabled={change.isPending}
              onChange={pick}
            />
          </label>
        </>
      }
    >
      <div
        className={s.posterDrop}
        data-dropping={dropping}
        onDragOver={over}
        onDragLeave={() => setDropping(false)}
        onDrop={drop}
      >
        {src ? (
          <img className={s.posterLarge} src={src} alt="" />
        ) : (
          <p>Drop an image here, or pause this release while you watch it and use its frame.</p>
        )}
      </div>
      <p className={ui.hint}>The list shows the middle of the picture, in a poster's shape.</p>
      {change.error && <ErrorText error={change.error} />}
    </Modal>
  );
}

/** `ArrowDown01` → `arrow down 01`, for reading and for a search. */
const words = (icon: string) =>
  icon
    .replace(/([a-z])([A-Z0-9])/g, "$1 $2")
    .replace(/([0-9])([A-Z])/g, "$1 $2")
    .toLowerCase();

/** Picks an icon from the library, uploads an image, or goes back to the plain folder. */
export function IconDialog({ folder, onClose }: { folder: NzbFolder; onClose: () => void }) {
  const queryClient = useQueryClient();
  const library = useIconLibrary(true);
  const [search, setSearch] = useState("");
  const fileId = useId();
  const path = { params: { path: { id: folder.id } } };
  const change = useMutation({
    mutationFn: async (to: { icon: string } | { file: File } | null) => {
      if (to === null) await unwrap(api.DELETE("/api/v1/nzb-library/folders/{id}/icon", path));
      else if ("icon" in to) {
        await unwrap(api.PUT("/api/v1/nzb-library/folders/{id}/icon", { ...path, body: to }));
      } else {
        const data = await hex(await fitted(to.file));
        await unwrap(
          api.PUT("/api/v1/nzb-library/folders/{id}/image", { ...path, body: { data } }),
        );
      }
    },
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
      onClose();
    },
  });
  const upload = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (file) change.mutate({ file });
  };

  const needles = search.toLowerCase().split(/\s+/).filter(Boolean);
  const names = Object.keys(library ?? {}).filter((name) => {
    const text = words(name);
    return needles.every((n) => text.includes(n));
  });

  return (
    <Modal
      open
      wide
      onOpenChange={(open) => !open && onClose()}
      title={`Icon of ${folder.name}`}
      busy={change.isPending}
      footer={
        <>
          <span className={s.current}>
            <FolderIcon folder={folder} size={24} /> Shown now
          </span>
          <Button disabled={change.isPending} onClick={onClose}>
            Close
          </Button>
        </>
      }
    >
      <div className={ui.toolbar}>
        <SearchBox
          id="nzb-icon-search"
          label="Search icons"
          placeholder="Film, star, heart…"
          value={search}
          onChange={setSearch}
        />
        <label className={cx(buttonClass("secondary", "sm"), s.upload)} htmlFor={fileId}>
          Upload image
          <input
            id={fileId}
            className="visually-hidden"
            type="file"
            accept={IMAGE_TYPES}
            disabled={change.isPending}
            onChange={upload}
          />
        </label>
        <Button
          disabled={change.isPending || !(folder.icon || folder.image_version)}
          onClick={() => change.mutate(null)}
        >
          Plain folder
        </Button>
      </div>
      {change.error && <ErrorText error={change.error} />}
      {library ? (
        <>
          <p className={ui.hint} aria-live="polite">
            {names.length > ICONS_SHOWN
              ? `The first ${ICONS_SHOWN} of ${names.length} icons. Search to find others.`
              : plural(names.length, "icon", "icons")}
          </p>
          <div className={s.iconGrid} role="group" aria-label="Icons">
            {names.slice(0, ICONS_SHOWN).map((name) => {
              const Icon = library[name as keyof typeof library];
              return (
                <button
                  key={name}
                  type="button"
                  className={s.iconChoice}
                  title={words(name)}
                  aria-label={words(name)}
                  aria-pressed={folder.icon === name}
                  disabled={change.isPending}
                  onClick={() => change.mutate({ icon: name })}
                >
                  <Icon size={22} aria-hidden="true" />
                </button>
              );
            })}
          </div>
        </>
      ) : (
        <Loading />
      )}
    </Modal>
  );
}
