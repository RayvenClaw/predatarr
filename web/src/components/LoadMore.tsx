import { loadMore, type MorePages } from "../api/queries";
import { Button, ErrorText, ui } from "./ui";

/**
 * The end of a list that loads page by page. A failed page is told here and keeps what loaded,
 * and pressing it again asks for that page only, so a page's own error state should skip
 * `isFetchNextPageError`.
 */
export function LoadMore({
  query,
  shown,
  total,
}: {
  query: MorePages & {
    hasNextPage: boolean;
    isFetchingNextPage: boolean;
    isFetchNextPageError: boolean;
    error: unknown;
  };
  /** With `total`, the button says how far the list is. */
  shown?: string;
  total?: string;
}) {
  return (
    <>
      {query.hasNextPage && (
        <div className={ui.loadMore}>
          <Button busy={query.isFetchingNextPage} onClick={() => void loadMore(query)}>
            Load more{shown && total ? ` (${shown} of ${total})` : ""}
          </Button>
        </div>
      )}
      {query.isFetchNextPageError && <ErrorText error={query.error} />}
    </>
  );
}
