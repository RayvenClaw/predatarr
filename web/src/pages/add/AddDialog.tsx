import { useState } from "react";
import { Link } from "react-router";
import { useArrOptions } from "../discovery/queries";
import {
  Button,
  buttonClass,
  Checkbox,
  ErrorText,
  Field,
  Modal,
  Select,
  ui,
} from "../../components/ui";
import type { Schemas } from "../../api/client";
import { releasesLink, useAddTitle, type LookupAddIn, type LookupTitle } from "./queries";
import s from "./Add.module.css";

const MONITOR = [
  { value: "all", label: "All episodes" },
  { value: "future", label: "Future episodes" },
  { value: "firstSeason", label: "First season" },
  { value: "latestSeason", label: "Latest season" },
  { value: "none", label: "Nothing" },
] as const;

const AVAILABILITY = [
  { value: "announced", label: "Announced" },
  { value: "inCinemas", label: "In cinemas" },
  { value: "released", label: "Released" },
] as const;

const SERIES_TYPES = [
  { value: "standard", label: "Standard" },
  { value: "anime", label: "Anime" },
  { value: "daily", label: "Daily" },
] as const;

const bare = (path: string) => path.replace(/[\\/]+$/, "");

/**
 * Where the title goes and how: an instance that lacks it, a root folder, a quality profile.
 * `presets` says per instance what to start with, such as how a film's series was added.
 */
export function AddDialog({
  title,
  presets = [],
  onClose,
}: {
  title: LookupTitle;
  presets?: Schemas["CollectionPreset"][];
  onClose: () => void;
}) {
  const movie = title.kind === "movie";
  const targets = title.instances.filter((i) => !i.arr_id);
  const [instanceId, setInstanceId] = useState(
    () =>
      (targets.find((i) => presets.some((p) => p.instance_id === i.instance_id)) ?? targets[0])
        ?.instance_id ?? 0,
  );
  const preset = presets.find((p) => p.instance_id === instanceId);
  const options = useArrOptions(movie ? "radarr" : "sonarr", instanceId);
  const [root, setRoot] = useState("");
  const [profile, setProfile] = useState(0);
  const [monitor, setMonitor] = useState<LookupAddIn["monitor"]>("all");
  const [availability, setAvailability] = useState<LookupAddIn["minimum_availability"]>();
  const available = availability ?? preset?.minimum_availability ?? "released";
  const [seriesType, setSeriesType] = useState<LookupAddIn["series_type"]>("standard");
  const [seasonFolder, setSeasonFolder] = useState(true);
  const [search, setSearch] = useState(true);
  const add = useAddTitle();
  // The preset, else the first of each, until one is chosen, and again when another instance is picked.
  const roots = options.data?.root_folders ?? [];
  const rootFolder = roots.includes(root)
    ? root
    : (roots.find((r) => bare(r) === bare(preset?.root_folder ?? "")) ?? roots[0] ?? "");
  const profiles = options.data?.quality_profiles ?? [];
  const profileId =
    (
      profiles.find((q) => q.id === profile) ??
      profiles.find((q) => q.id === preset?.quality_profile_id) ??
      profiles[0]
    )?.id ?? 0;
  // A list with nothing to choose: still on its way, not to be had, or empty in the *arr itself.
  const empty = options.isPending ? "Loading…" : options.isError ? "Not known" : "None there yet";
  const tags = preset?.tags ?? [];
  const done = add.data;
  const where = title.instances.find((i) => i.instance_id === instanceId)?.name ?? "";

  const submit = () => {
    if (!rootFolder || !profileId) return;
    add.mutate({
      instance_id: instanceId,
      ...(movie ? { tmdb_id: title.tmdb_id } : { tvdb_id: title.tvdb_id }),
      root_folder: rootFolder,
      quality_profile_id: profileId,
      search_on_add: search,
      ...(tags.length > 0 ? { tags } : {}),
      ...(movie
        ? { minimum_availability: available }
        : { monitor, series_type: seriesType, season_folder: seasonFolder }),
    });
  };

  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title={done ? (done.added ? "Added" : "Already there") : `Add ${title.title}`}
      description={
        done
          ? undefined
          : movie
            ? "The film goes to the Radarr you choose."
            : "The series goes to the Sonarr you choose."
      }
      busy={add.isPending}
      footer={
        done ? (
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        ) : (
          <>
            <Button disabled={add.isPending} onClick={onClose}>
              Cancel
            </Button>
            <Button
              variant="primary"
              busy={add.isPending}
              disabled={!rootFolder || !profileId || add.isPending}
              onClick={submit}
            >
              {search ? "Add and search" : "Add"}
            </Button>
          </>
        )
      }
    >
      {done ? (
        <div className={s.doneBox}>
          <p role="status">
            {done.added
              ? `${title.title} was added to ${where}.${search ? " It searches for releases now." : ""}`
              : `${where} has ${title.title} already.`}
          </p>
          <div className={s.actions}>
            {done.library_id ? (
              <Link className={buttonClass("secondary", "sm")} to={`/library/${done.library_id}`}>
                Open in the library
              </Link>
            ) : (
              <span className={ui.hint}>It shows in the library in a moment.</span>
            )}
            <Link className={buttonClass("secondary", "sm")} to={releasesLink(title)}>
              Find releases yourself
            </Link>
          </div>
        </div>
      ) : (
        <div className={s.dialogForm}>
          {targets.length > 1 && (
            <Field label={movie ? "Radarr" : "Sonarr"}>
              {(p) => (
                <Select
                  {...p}
                  value={instanceId}
                  onChange={(e) => setInstanceId(Number(e.target.value))}
                >
                  {targets.map((i) => (
                    <option key={i.instance_id} value={i.instance_id}>
                      {i.name}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
          )}
          <Field label="Root folder">
            {(p) => (
              <Select {...p} value={rootFolder} onChange={(e) => setRoot(e.target.value)}>
                {roots.length === 0 && <option value="">{empty}</option>}
                {roots.map((r) => (
                  <option key={r} value={r}>
                    {r}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Quality profile">
            {(p) => (
              <Select
                {...p}
                value={profileId || ""}
                onChange={(e) => setProfile(Number(e.target.value))}
              >
                {profiles.length === 0 && <option value="">{empty}</option>}
                {profiles.map((q) => (
                  <option key={q.id} value={q.id}>
                    {q.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <ErrorText error={options.error} />
          {movie ? (
            <Field label="Available when" hint="When Radarr starts to look for it.">
              {(p) => (
                <Select
                  {...p}
                  value={available}
                  onChange={(e) => setAvailability(e.target.value as typeof available)}
                >
                  {AVAILABILITY.map((a) => (
                    <option key={a.value} value={a.value}>
                      {a.label}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
          ) : (
            <>
              <Field label="Monitor">
                {(p) => (
                  <Select
                    {...p}
                    value={monitor ?? "all"}
                    onChange={(e) => setMonitor(e.target.value as typeof monitor)}
                  >
                    {MONITOR.map((m) => (
                      <option key={m.value} value={m.value}>
                        {m.label}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
              <Field label="Series type">
                {(p) => (
                  <Select
                    {...p}
                    value={seriesType}
                    onChange={(e) => setSeriesType(e.target.value as typeof seriesType)}
                  >
                    {SERIES_TYPES.map((m) => (
                      <option key={m.value} value={m.value}>
                        {m.label}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
              <Checkbox
                label="One folder per season"
                checked={seasonFolder}
                onChange={setSeasonFolder}
              />
            </>
          )}
          {tags.length > 0 && (
            <p className={ui.hint}>
              Tagged {tags.join(", ")}, like the parts you have, so the same target judges it.
            </p>
          )}
          <Checkbox
            label="Search for it right away"
            hint="The instance looks for releases as soon as it has the title."
            checked={search}
            onChange={setSearch}
          />
          <ErrorText error={add.error} />
        </div>
      )}
    </Modal>
  );
}
