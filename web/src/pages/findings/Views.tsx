/** Saved Findings filters: open one, save the current one, pin it, delete it (SPEC §9.2.1). */
import { useMutation } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { useLocation, useNavigate } from "react-router";
import { api, unwrap } from "../../api/client";
import { Menu, MenuItem, MenuLabel, MenuSeparator } from "../../components/Menu";
import { Button, Checkbox, Confirm, ErrorText, Field, Modal, ui } from "../../components/ui";
import { shows, useRefreshViews, useSavedViews, type SavedView } from "../../lib/views";

const NAME_MAX = 40;

function ViewDialog({
  view,
  query,
  onClose,
}: {
  /** The view to change, or none to save `query` as a new one. */
  view?: SavedView;
  query: string;
  onClose: () => void;
}) {
  const id = useId();
  const refresh = useRefreshViews();
  const [name, setName] = useState(view?.name ?? "");
  const [sidebar, setSidebar] = useState(view?.sidebar ?? true);
  const [dashboard, setDashboard] = useState(view?.dashboard ?? false);
  const [touched, setTouched] = useState(false);
  const nameError = name.trim() ? undefined : "Give it a name.";
  const save = useMutation({
    mutationFn: () => {
      const body = { name: name.trim(), query: view?.query ?? query, sidebar, dashboard };
      return view
        ? unwrap(api.PUT("/api/v1/views/{id}", { params: { path: { id: view.id } }, body }))
        : unwrap(api.POST("/api/v1/views", { body }));
    },
    onSuccess: () => {
      void refresh();
      onClose();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTouched(true);
    if (!nameError) save.mutate();
  };
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title={view ? "Change the view" : "Save this view"}
      description={
        view
          ? "Its name and where it is pinned."
          : "Keeps the filters, sort and grouping you see now. Only you see your views."
      }
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={`${id}-form`} variant="primary" busy={save.isPending}>
            Save
          </Button>
        </>
      }
    >
      <form id={`${id}-form`} onSubmit={submit} noValidate>
        <Field label="Name" error={touched ? nameError : undefined}>
          {(p) => (
            <input
              {...p}
              data-autofocus
              className={ui.input}
              maxLength={NAME_MAX}
              placeholder="Anime without German"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Checkbox label="Show in the sidebar" checked={sidebar} onChange={setSidebar} />
        <Checkbox
          label="Show on the dashboard"
          hint="With how many items it holds."
          checked={dashboard}
          onChange={setDashboard}
        />
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}

export function ViewsMenu({ query }: { query: string }) {
  const views = useSavedViews();
  const refresh = useRefreshViews();
  const navigate = useNavigate();
  const { search } = useLocation();
  const [dialog, setDialog] = useState<"new" | SavedView | null>(null);
  const [doomed, setDoomed] = useState<SavedView | null>(null);
  const list = views.data ?? [];
  const current = list.find((v) => shows(v, search));
  return (
    <>
      <Menu
        align="end"
        button={{
          size: "sm",
          className: current ? ui.activeFilter : undefined,
          children: (
            <>
              {current ? `View: ${current.name}` : "Views"}
              <span aria-hidden="true">▾</span>
            </>
          ),
        }}
      >
        {list.length > 0 && <MenuLabel>Saved views</MenuLabel>}
        {list.map((v) => (
          <MenuItem
            key={v.id}
            type="radio"
            checked={v === current}
            onSelect={() => void navigate(`/findings?${v.query}`)}
          >
            {v.name}
          </MenuItem>
        ))}
        {list.length > 0 && <MenuSeparator />}
        {current ? (
          <>
            <MenuItem onSelect={() => setDialog(current)}>Change this view…</MenuItem>
            <MenuItem onSelect={() => setDoomed(current)}>Delete this view…</MenuItem>
          </>
        ) : (
          <MenuItem onSelect={() => setDialog("new")}>Save this view…</MenuItem>
        )}
      </Menu>
      {dialog && (
        <ViewDialog
          view={dialog === "new" ? undefined : dialog}
          query={query}
          onClose={() => setDialog(null)}
        />
      )}
      <Confirm
        shown={doomed !== null}
        onHide={() => setDoomed(null)}
        title={`Delete the view “${doomed?.name ?? ""}”?`}
        description="Only the saved filter goes; no item changes."
        confirmLabel="Delete view"
        onConfirm={async () => {
          if (!doomed) return;
          await unwrap(api.DELETE("/api/v1/views/{id}", { params: { path: { id: doomed.id } } }));
          await refresh();
        }}
      />
    </>
  );
}
