/**
 * The files of a release (docs/specs/streaming.md §22): shown when it holds no video this player can
 * open, or when the user asks for them. A video plays, a picture and a book open in the page, and
 * every other file is listed and nothing more.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { BookOpen, File, Film, Folder as FolderIcon, Image as ImageIcon, Lock } from "lucide-react";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import {
  buttonClass,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
} from "../../components/ui";
import { useIsViewer } from "../../app/viewer";
import { Book } from "./Book";
import {
  baseName,
  fileUrl,
  filesKey,
  kindOf,
  packingNote,
  sizeText,
  tree,
  type Entry,
  type Folder,
  type Kind,
} from "./files";
import s from "./Files.module.css";
import { Picture } from "./Picture";
import { streamKey, type StreamInfo } from "./stream";

const ICONS: Record<Kind, typeof File> = {
  video: Film,
  image: ImageIcon,
  epub: BookOpen,
  other: File,
};

const VERB: Record<Exclude<Kind, "other">, string> = { video: "Play", image: "View", epub: "Read" };

/** Folders open by default up to this many files; a long list starts closed. */
const OPEN_BELOW = 300;

function Row({
  stream,
  entry,
  busy,
  onOpen,
  onMark,
}: {
  stream: string;
  entry: Entry;
  busy: boolean;
  onOpen: (e: Entry) => void;
  onMark: (e: Entry, watched: boolean) => void;
}) {
  const viewer = useIsViewer();
  const kind = kindOf(entry);
  const Icon = ICONS[kind];
  const note = packingNote(entry);
  const label = baseName(entry.name);
  return (
    <li className={s.row} data-kind={kind}>
      <Icon size={16} aria-hidden="true" />
      <span className={s.name}>
        {label}
        {entry.watched && <Chip tone="ok">Watched</Chip>}
        {note && (
          <span className={s.note}>
            {entry.encrypted && <Lock size={11} aria-hidden="true" />} {note}
          </span>
        )}
      </span>
      <span className={s.size}>{sizeText(entry)}</span>
      {kind === "video" && entry.resume_key && (
        <Button
          size="sm"
          aria-label={`${entry.watched ? "Mark unwatched" : "Mark watched"} ${label}`}
          onClick={() => onMark(entry, !entry.watched)}
        >
          {entry.watched ? "Unwatched" : "Watched"}
        </Button>
      )}
      {viewer ? (
        <span />
      ) : (
        <a
          className={buttonClass("secondary", "sm")}
          href={fileUrl(stream, entry.id, "download")}
          download
          aria-label={`Download ${label}`}
        >
          Download
        </a>
      )}
      {kind === "other" ? (
        <span />
      ) : (
        <Button
          size="sm"
          variant={kind === "video" ? "primary" : "secondary"}
          busy={busy}
          aria-label={`${VERB[kind]} ${label}`}
          onClick={() => onOpen(entry)}
        >
          {VERB[kind]}
        </Button>
      )}
    </li>
  );
}

function Level({
  stream,
  folder,
  open,
  playing,
  onOpen,
  onMark,
}: {
  stream: string;
  folder: Folder;
  open: boolean;
  playing: number | null;
  onOpen: (e: Entry) => void;
  onMark: (e: Entry, watched: boolean) => void;
}) {
  return (
    <ul>
      {folder.folders.map((f) => (
        <li key={f.path}>
          <details className={s.folder} open={open}>
            <summary>
              <FolderIcon size={16} aria-hidden="true" />
              {f.name}
              <Chip tone="outline">{f.count}</Chip>
            </summary>
            <Level
              stream={stream}
              folder={f}
              open={open}
              playing={playing}
              onOpen={onOpen}
              onMark={onMark}
            />
          </details>
        </li>
      ))}
      {folder.files.map((e) => (
        <Row
          key={e.id}
          stream={stream}
          entry={e}
          busy={playing === e.id}
          onOpen={onOpen}
          onMark={onMark}
        />
      ))}
    </ul>
  );
}

export function FileBrowser({ info }: { info: StreamInfo }) {
  const queryClient = useQueryClient();
  const viewer = useIsViewer();
  const files = useQuery({
    queryKey: filesKey(info.id),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/stream/{id}/files", { params: { path: { id: info.id } }, signal })),
    // The names of a release do not change while the stream lives, but its marks and resume
    // points do while a video plays: read them again whenever the list comes back.
    staleTime: Infinity,
    refetchOnMount: "always",
  });
  const [picture, setPicture] = useState<number | null>(null);
  const [book, setBook] = useState<Entry | null>(null);
  const play = useMutation({
    mutationFn: (n: number) =>
      unwrap(
        api.POST("/api/v1/stream/{id}/files/{n}/play", { params: { path: { id: info.id, n } } }),
      ),
    onSuccess: (next) => queryClient.setQueryData<StreamInfo>(streamKey(info.id), next),
  });

  // The mark goes to the server and into the list at once. It sends no seconds: the list may be
  // older than a place the player saved since, here or on another device, and the server keeps that.
  const mark = useMutation({
    mutationFn: ({ e, watched }: { e: Entry; watched: boolean }) =>
      unwrap(
        api.PUT("/api/v1/positions/{key}", {
          params: { path: { key: e.resume_key } },
          body: { watched },
        }),
      ),
    onSuccess: (_, { e, watched }) =>
      queryClient.setQueryData<typeof files.data>(
        filesKey(info.id),
        (old) =>
          old && {
            ...old,
            entries: old.entries.map((x) => (x.id === e.id ? { ...x, watched } : x)),
          },
      ),
  });

  if (files.error && !files.data) {
    return (
      <ErrorState
        title="Could not list the files"
        error={files.error}
        onRetry={() => void files.refetch()}
      />
    );
  }
  if (!files.data) return <Loading label="Listing the files…" />;
  const { entries, truncated } = files.data;
  if (book) return <Book id={info.id} entry={book} onClose={() => setBook(null)} />;

  const root = tree(entries);
  const open = (e: Entry) => {
    const kind = kindOf(e);
    if (kind === "video") play.mutate(e.id);
    else if (kind === "image") setPicture(e.id);
    else if (kind === "epub") setBook(e);
  };
  const videos = entries.filter((e) => kindOf(e) === "video").length;
  return (
    <>
      {info.notice && (
        <p role="alert" className={s.hint}>
          {info.notice.message}
        </p>
      )}
      <Card>
        <div className={s.head}>
          <h2>Files in this release</h2>
          <span className={s.size}>{entries.length} files</span>
        </div>
        <p className={s.hint}>
          {videos === 0
            ? "This release has no video this player can open. "
            : "Pick a video to play. "}
          Pictures and books open here{viewer ? "." : ", and any file can be downloaded."}
        </p>
        {entries.length === 0 ? (
          <EmptyState title="Nothing to list">The release holds no files.</EmptyState>
        ) : (
          <div className={s.browser}>
            <div className={s.list}>
              <Level
                stream={info.id}
                folder={root}
                open={entries.length <= OPEN_BELOW}
                playing={play.isPending ? (play.variables ?? null) : null}
                onOpen={open}
                onMark={(e, watched) => mark.mutate({ e, watched })}
              />
            </div>
          </div>
        )}
        {truncated && <p className={s.hint}>The release holds more files than are listed here.</p>}
        {play.error && <ErrorText error={play.error} />}
        {mark.error && <ErrorText error={mark.error} />}
      </Card>
      {picture !== null && (
        <Picture
          id={info.id}
          pictures={entries.filter((e) => kindOf(e) === "image")}
          start={picture}
          onClose={() => setPicture(null)}
        />
      )}
    </>
  );
}
