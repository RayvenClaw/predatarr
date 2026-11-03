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
}: {
  stream: string;
  entry: Entry;
  busy: boolean;
  onOpen: (e: Entry) => void;
}) {
  const kind = kindOf(entry);
  const Icon = ICONS[kind];
  const note = packingNote(entry);
  const label = baseName(entry.name);
  return (
    <li className={s.row} data-kind={kind}>
      <Icon size={16} aria-hidden="true" />
      <span className={s.name}>
        {label}
        {note && (
          <span className={s.note}>
            {entry.encrypted && <Lock size={11} aria-hidden="true" />} {note}
          </span>
        )}
      </span>
      <span className={s.size}>{sizeText(entry)}</span>
      <a
        className={buttonClass("secondary", "sm")}
        href={fileUrl(stream, entry.id, "download")}
        download
        aria-label={`Download ${label}`}
      >
        Download
      </a>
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
}: {
  stream: string;
  folder: Folder;
  open: boolean;
  playing: number | null;
  onOpen: (e: Entry) => void;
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
            <Level stream={stream} folder={f} open={open} playing={playing} onOpen={onOpen} />
          </details>
        </li>
      ))}
      {folder.files.map((e) => (
        <Row key={e.id} stream={stream} entry={e} busy={playing === e.id} onOpen={onOpen} />
      ))}
    </ul>
  );
}

export function FileBrowser({ info }: { info: StreamInfo }) {
  const queryClient = useQueryClient();
  const files = useQuery({
    queryKey: filesKey(info.id),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/stream/{id}/files", { params: { path: { id: info.id } }, signal })),
    // The names of a release do not change while the stream lives.
    staleTime: Infinity,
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
            ? "This release has no video this player can open. Pictures and books open here, and any file can be downloaded."
            : "Pick a video to play. Pictures and books open here, and any file can be downloaded."}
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
              />
            </div>
          </div>
        )}
        {truncated && <p className={s.hint}>The release holds more files than are listed here.</p>}
        {play.error && <ErrorText error={play.error} />}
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
