/**
 * A book of a release (docs/specs/streaming.md §22.4). The server hands over plain blocks of text
 * (no HTML, no styles, no links), which are drawn here in the page's own typography.
 */
import { useQuery } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { useState } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { Button, Card, ErrorState, Loading, Select } from "../../components/ui";
import { baseName, fileUrl, type Entry, type EpubBlock } from "./files";
import s from "./Files.module.css";

type Run = Schemas["EpubRun"];

function Styled({ run }: { run: Run }) {
  let node: ReactNode = run.text;
  if (run.code) node = <code>{node}</code>;
  if (run.sup) node = <sup>{node}</sup>;
  if (run.sub) node = <sub>{node}</sub>;
  if (run.italic) node = <em>{node}</em>;
  if (run.bold) node = <strong>{node}</strong>;
  return <>{node}</>;
}

const Runs = ({ runs }: { runs: Run[] }) => runs.map((run, i) => <Styled key={i} run={run} />);

/** The page's own headings sit below its title: a book's h1 is an h2 here. */
const HEADING: Record<string, string> = {
  h1: "h2",
  h2: "h3",
  h3: "h4",
  h4: "h5",
  h5: "h6",
  h6: "h6",
};

function Block({ id, entry, block }: { id: string; entry: Entry; block: EpubBlock }) {
  const depth = Math.min(block.depth, 8);
  switch (block.kind) {
    case "h1":
    case "h2":
    case "h3":
    case "h4":
    case "h5":
    case "h6":
      return createElement(HEADING[block.kind] ?? "h3", null, <Runs runs={block.runs} />);
    case "quote":
      return (
        <blockquote data-depth={depth}>
          <Runs runs={block.runs} />
        </blockquote>
      );
    case "li":
      return (
        <div className={s.item} data-depth={depth}>
          <span className={s.marker}>{block.marker}</span>
          <span>
            <Runs runs={block.runs} />
          </span>
        </div>
      );
    case "pre":
      return (
        <pre>
          <Runs runs={block.runs} />
        </pre>
      );
    case "hr":
      return <hr />;
    case "image":
      return block.resource == null ? null : (
        <img
          className={s.illustration}
          src={fileUrl(id, entry.id, `epub/resources/${block.resource}`)}
          alt={block.alt}
          loading="lazy"
        />
      );
    default:
      return (
        <p>
          <Runs runs={block.runs} />
        </p>
      );
  }
}

export function Book({ id, entry, onClose }: { id: string; entry: Entry; onClose: () => void }) {
  const [chapter, setChapter] = useState(0);
  const book = useQuery({
    queryKey: ["stream-book", id, entry.id],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/stream/{id}/files/{n}/epub", {
          params: { path: { id, n: entry.id } },
          signal,
        }),
      ),
    staleTime: Infinity,
  });
  const page = useQuery({
    queryKey: ["stream-book", id, entry.id, chapter],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/stream/{id}/files/{n}/epub/chapters/{c}", {
          params: { path: { id, n: entry.id, c: chapter } },
          signal,
        }),
      ),
    staleTime: Infinity,
    enabled: book.isSuccess,
  });
  const chapters = book.data?.chapters ?? [];
  const last = chapters.length - 1;
  const title = book.data?.title || baseName(entry.name);
  const by = book.data?.authors.join(", ");
  const go = (to: number) => setChapter(Math.min(last, Math.max(0, to)));

  return (
    <Card>
      <div className={s.book}>
        <div className={s.head}>
          <h2>{title}</h2>
          <Button onClick={onClose}>Back to the files</Button>
        </div>
        {by && <p className={s.hint}>{by}</p>}
        {book.error ? (
          <ErrorState
            title="Could not open this book"
            error={book.error}
            onRetry={() => void book.refetch()}
          />
        ) : !book.data ? (
          <Loading label="Opening the book…" />
        ) : (
          <>
            <div className={s.bookBar}>
              <Button disabled={chapter === 0} onClick={() => go(chapter - 1)}>
                Previous
              </Button>
              <Select
                aria-label="Chapter"
                value={chapter}
                onChange={(e) => go(Number(e.currentTarget.value))}
              >
                {chapters.map((c) => (
                  <option key={c.index} value={c.index}>
                    {c.title}
                  </option>
                ))}
              </Select>
              <Button disabled={chapter >= last} onClick={() => go(chapter + 1)}>
                Next
              </Button>
            </div>
            {page.error ? (
              <ErrorState
                title="Could not read this chapter"
                error={page.error}
                onRetry={() => void page.refetch()}
              />
            ) : !page.data ? (
              <Loading label="Reading the chapter…" />
            ) : (
              <article className={s.page} aria-label={page.data.title}>
                {page.data.blocks.map((b, i) => (
                  <Block key={i} id={id} entry={entry} block={b} />
                ))}
                {page.data.cut && <p className={s.cut}>The rest of this chapter is not shown.</p>}
              </article>
            )}
          </>
        )}
      </div>
    </Card>
  );
}
