import type { Instance, ItemSummary } from "../api/queries";

export const SETTINGS: Instance["settings"] = {
  batch_missing: 5,
  batch_upgrade: 5,
  cycle_interval: 900,
  daily_search_cap: 200,
  exhausted_retry_after: 2_592_000,
  full_sync_interval: 86_400,
  hourly_search_cap: 20,
  http_concurrency: 4,
  hunt_audio: true,
  hunt_missing: true,
  hunt_quality: true,
  import_timeout: 172_800,
  item_cooldown: 604_800,
  max_attempts: 3,
  max_queue: 10,
  monitored_only: true,
  order: "least_recently_searched",
  season_pack_threshold: 0.5,
  skip_unreleased: true,
  subtitle_fix: "report",
};

export function instance(over: Partial<Instance> = {}): Instance {
  return {
    id: 1,
    kind: "radarr",
    name: "Radarr",
    base_url: "https://radarr.example.com",
    allow_http: false,
    enabled: true,
    api_key_set: true,
    settings: SETTINGS,
    items: 120,
    run: { running: true, syncing: false, done: 0, total: 0, next_sync_at: null, phase: null },
    last_sync: { at: 1_700_000_000, ok: true, error: null, report: null },
    paused_reason: null,
    version: "5.14.0",
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    ...over,
  };
}

export function item(id: number, over: Partial<ItemSummary> = {}): ItemSummary {
  return {
    id,
    instance_id: 1,
    instance_name: "Radarr",
    media: "movie",
    title: `Movie ${id}`,
    year: 2020,
    status: "violation",
    kinds: ["audio"],
    inferred: false,
    audio: ["eng"],
    subs_embedded: [],
    subs_external: [],
    quality: "Bluray-1080p",
    cf_score: 0,
    monitored: true,
    hunt_state: "idle",
    attempts: 0,
    has_poster: false,
    ...over,
  };
}
