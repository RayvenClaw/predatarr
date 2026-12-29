//! Outbound notifications (docs/specs/notifications.md): ntfy, a webhook or email, through the
//! saved proxies like every other outbound call.
//!
//! Code anywhere raises an [`Event`] with [`raise`], which never blocks and does nothing until
//! [`start`] ran. The worker gathers events for a minute per kind and instance, so a burst becomes
//! one message with a count, and sends a kind again at most every ten minutes. A message names no
//! release, folder, title, provider, user or address: only counts and the instance's own name.

pub mod channel;
pub mod deliver;
pub mod smtp;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::mpsc;
use utoipa::ToSchema;

use crate::arr::HttpClient;
use crate::db::notify as db;
use crate::secrets::SecretKey;

/// What can be notified about. Each channel picks its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Items used every search attempt without a fix.
    ItemsExhausted,
    /// Items a hunt or Bazarr brought up to their target.
    ItemsFixed,
    /// Queue automation proposed or took an import or removal.
    QueueAction,
    /// A Usenet provider was paused after repeated failures.
    UsenetPaused,
    /// A paused Usenet provider answers again.
    UsenetBack,
    /// A scheduled database snapshot failed.
    BackupFailed,
    /// Sign-in or two-factor codes were locked after repeated failures.
    LoginLocked,
    /// Discovery found titles that wait for approval.
    DiscoveryProposed,
    /// A download in the *arr queue made no progress for the warning time.
    QueueNoProgress,
    /// The weekly (or manual) database integrity check found damage.
    IntegrityFailed,
    /// Free space on the data volume is low.
    DiskLow,
    /// A saved NZB in the library is partly or wholly gone from Usenet.
    LibraryRotted,
    /// An instance stopped: paused because the *arr refused the key (`auth`), or not answering
    /// several cycles in a row (`unreachable`).
    InstancePaused,
    /// An instance works again: a timed key retry was answered (`retry`), or it answers again
    /// (`reachable`).
    InstanceBack,
    /// An indexer refused the credentials and waits for a timed retry.
    IndexerDisabled,
    /// The *arr's health list holds automatic searches back (`indexers`, `download_client`).
    ArrHealthGate,
    /// A full sync was not applied: far fewer items (`items`) or many files gone at once (`files`).
    LibraryHeld,
    /// The TLS certificate predatarr serves ends within 14 days (`expiring`) or has ended (`expired`).
    CertificateExpiring,
    /// The download client linked to an instance is paused (`paused`) or out of disk space (`disk_full`).
    DownloadClientHeld,
    /// The end date typed for an indexer or Usenet account is within 14 days (`indexer_14`,
    /// `usenet_14`), within 3 (`indexer_3`, `usenet_3`) or has passed (`indexer_ended`, `usenet_ended`).
    AccountExpiring,
}

impl Kind {
    pub const ALL: [Kind; 20] = [
        Kind::ItemsExhausted,
        Kind::ItemsFixed,
        Kind::QueueAction,
        Kind::UsenetPaused,
        Kind::UsenetBack,
        Kind::BackupFailed,
        Kind::LoginLocked,
        Kind::DiscoveryProposed,
        Kind::QueueNoProgress,
        Kind::IntegrityFailed,
        Kind::DiskLow,
        Kind::LibraryRotted,
        Kind::InstancePaused,
        Kind::InstanceBack,
        Kind::IndexerDisabled,
        Kind::ArrHealthGate,
        Kind::LibraryHeld,
        Kind::CertificateExpiring,
        Kind::DownloadClientHeld,
        Kind::AccountExpiring,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ItemsExhausted => "items_exhausted",
            Kind::ItemsFixed => "items_fixed",
            Kind::QueueAction => "queue_action",
            Kind::UsenetPaused => "usenet_paused",
            Kind::UsenetBack => "usenet_back",
            Kind::BackupFailed => "backup_failed",
            Kind::LoginLocked => "login_locked",
            Kind::DiscoveryProposed => "discovery_proposed",
            Kind::QueueNoProgress => "queue_no_progress",
            Kind::IntegrityFailed => "integrity_failed",
            Kind::DiskLow => "disk_low",
            Kind::LibraryRotted => "library_rotted",
            Kind::InstancePaused => "instance_paused",
            Kind::InstanceBack => "instance_back",
            Kind::IndexerDisabled => "indexer_disabled",
            Kind::ArrHealthGate => "arr_health_gate",
            Kind::LibraryHeld => "library_held",
            Kind::CertificateExpiring => "certificate_expiring",
            Kind::DownloadClientHeld => "download_client_held",
            Kind::AccountExpiring => "account_expiring",
        }
    }

    /// Something is wrong and may need a hand, rather than news.
    pub fn urgent(self) -> bool {
        matches!(
            self,
            Kind::UsenetPaused
                | Kind::BackupFailed
                | Kind::LoginLocked
                | Kind::IntegrityFailed
                | Kind::DiskLow
                | Kind::InstancePaused
                | Kind::IndexerDisabled
                | Kind::LibraryHeld
                | Kind::CertificateExpiring
                | Kind::DownloadClientHeld
                | Kind::AccountExpiring
        )
    }

    /// The GUI page about it, under the base path.
    fn page(self) -> &'static str {
        match self {
            Kind::ItemsExhausted => "/findings",
            Kind::ItemsFixed => "/history",
            Kind::QueueAction | Kind::QueueNoProgress | Kind::DownloadClientHeld => "/downloads",
            Kind::UsenetPaused | Kind::UsenetBack => "/streams",
            Kind::BackupFailed => "/settings/data",
            Kind::LoginLocked | Kind::IntegrityFailed | Kind::DiskLow | Kind::CertificateExpiring => "/settings/system",
            Kind::DiscoveryProposed => "/discovery",
            Kind::LibraryRotted => "/nzb-library",
            Kind::InstancePaused | Kind::InstanceBack | Kind::ArrHealthGate | Kind::LibraryHeld => "/instances",
            Kind::IndexerDisabled | Kind::AccountExpiring => "/indexers",
        }
    }
}

/// One thing that happened. `detail` is a fixed code from the code that raised it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Event {
    pub kind: Kind,
    pub instance_id: Option<i64>,
    pub detail: &'static str,
}

impl Event {
    pub fn new(kind: Kind) -> Self {
        Self { kind, instance_id: None, detail: "" }
    }

    pub fn instance(mut self, id: i64) -> Self {
        self.instance_id = Some(id);
        self
    }

    pub fn detail(mut self, detail: &'static str) -> Self {
        self.detail = detail;
        self
    }
}

/// What a channel sends: the same text for every kind of channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    pub event: &'static str,
    pub title: String,
    pub body: String,
    pub count: u32,
    pub instance: Option<String>,
    pub urgent: bool,
    /// The GUI page, when predatarr knows its public address (`PREDATARR_PUBLIC_ORIGIN`).
    pub link: Option<String>,
    pub at: i64,
}

fn plural(n: u32, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// The words for `count` events of one kind on one instance. Fixed text plus numbers and the
/// instance's name: nothing a release, a person or the network supplied.
pub fn message(e: &Event, count: u32, instance: Option<&str>, origin: Option<&str>, at: i64) -> Message {
    let on = instance.map(|n| format!(" on {n}")).unwrap_or_default();
    let who = instance.unwrap_or("An instance");
    let (title, body) = match e.kind {
        Kind::ItemsExhausted => (
            "Items out of search attempts".to_owned(),
            format!("{}{on} used every search attempt without a fix.", plural(count, "item", "items")),
        ),
        Kind::ItemsFixed => (
            "Items fixed".to_owned(),
            format!("{}{on} now {} the target.", plural(count, "item", "items"), if count == 1 { "meets" } else { "meet" }),
        ),
        Kind::QueueAction => (
            "Downloads handled".to_owned(),
            format!(
                "Queue automation proposed or took {}{on}.",
                plural(count, "import or removal", "imports or removals")
            ),
        ),
        Kind::UsenetPaused => (
            "Usenet provider paused".to_owned(),
            if count == 1 {
                "A Usenet provider was paused after repeated failures.".to_owned()
            } else {
                format!("Usenet providers were paused {count} times after repeated failures.")
            },
        ),
        Kind::UsenetBack => ("Usenet provider back".to_owned(), "A paused Usenet provider answers again.".to_owned()),
        Kind::BackupFailed => (
            "Database snapshot failed".to_owned(),
            match e.detail {
                "disk_full" => "A scheduled database snapshot failed: the disk is full.".to_owned(),
                _ => "A scheduled database snapshot failed. The log says why.".to_owned(),
            },
        ),
        Kind::LoginLocked => (
            "Sign-in locked".to_owned(),
            match e.detail {
                "two_factor" => format!(
                    "Two-factor codes were locked after repeated wrong codes ({}).",
                    plural(count, "time", "times")
                ),
                _ => format!("Sign-in was locked after repeated failures ({}).", plural(count, "time", "times")),
            },
        ),
        Kind::DiscoveryProposed => (
            "New titles to approve".to_owned(),
            format!("Discovery found {} waiting for approval.", plural(count, "title", "titles")),
        ),
        Kind::IntegrityFailed => (
            "Database check failed".to_owned(),
            "The database integrity check found damage. Stop predatarr and restore a snapshot (`predatarr restore`) before more is lost.".to_owned(),
        ),
        Kind::DiskLow => (
            "Disk space is low".to_owned(),
            "The data volume is nearly full. Free space before snapshots and the database fail.".to_owned(),
        ),
        Kind::LibraryRotted => (
            "Saved NZB is gone".to_owned(),
            format!("{} in the NZB library can no longer be fully downloaded from Usenet.", plural(count, "saved NZB", "saved NZBs")),
        ),
        Kind::QueueNoProgress => (
            "Downloads without progress".to_owned(),
            format!("{} in the queue made no progress for a while.", plural(count, "download", "downloads")),
        ),
        Kind::InstancePaused => match e.detail {
            "unreachable" => (
                "Instance not answering".to_owned(),
                format!("{who} does not answer. Hunting waits until it does."),
            ),
            _ => (
                "Instance paused".to_owned(),
                format!(
                    "{who} refused the API key and is paused. predatarr tries the key again after 1 h, 6 h, then daily."
                ),
            ),
        },
        Kind::InstanceBack => (
            "Instance back".to_owned(),
            match e.detail {
                "retry" => format!("{who} accepted the API key again and is no longer paused."),
                _ => format!("{who} answers again."),
            },
        ),
        Kind::IndexerDisabled => (
            "Indexer refused the credentials".to_owned(),
            format!(
                "{} refused the credentials and {} tried again later.",
                plural(count, "indexer", "indexers"),
                if count == 1 { "is" } else { "are" }
            ),
        ),
        Kind::ArrHealthGate => (
            "Searches held back".to_owned(),
            match e.detail {
                "download_client" => format!("{who} reports no working download client: automatic searches wait."),
                "import" => format!("{who} reports that it cannot import: automatic searches wait."),
                _ => format!("{who} reports that it cannot search: automatic searches wait."),
            },
        ),
        Kind::LibraryHeld => (
            "Library not updated".to_owned(),
            match e.detail {
                "files" => format!(
                    "{who} reported many files missing at once. The library is not updated until the next sync agrees or you accept it."
                ),
                _ => format!(
                    "{who} returned far fewer items than are stored. The library is not updated until the next sync agrees or you accept it."
                ),
            },
        ),
        Kind::DownloadClientHeld => (
            "Download client holds downloads".to_owned(),
            match e.detail {
                "disk_full" => format!("The download client of {who} is out of disk space: downloads wait, and so do automatic searches."),
                _ => format!("The download client of {who} is paused: downloads wait, and so do automatic searches."),
            },
        ),
        Kind::AccountExpiring => {
            let (what, many, page) = if e.detail.starts_with("usenet") {
                ("Usenet account", "Usenet accounts", "under Settings, Connections")
            } else {
                ("indexer account", "indexer accounts", "on the Indexers page")
            };
            let n = plural(count, what, many);
            let (verb, has) = if count == 1 { ("ends", "has") } else { ("end", "have") };
            match e.detail {
                "indexer_ended" | "usenet_ended" => (
                    "Paid account ended".to_owned(),
                    format!("{n} {has} passed the end date you entered. Renew it, or change the date {page}."),
                ),
                "indexer_3" | "usenet_3" => (
                    "Paid account ends in days".to_owned(),
                    format!("{n} {verb} within 3 days. Renew it, or change the date {page}."),
                ),
                _ => (
                    "Paid account ends soon".to_owned(),
                    format!("{n} {verb} within 14 days. Renew it, or change the date {page}."),
                ),
            }
        }
        Kind::CertificateExpiring => (
            "TLS certificate ending".to_owned(),
            match e.detail {
                "expired" => "The TLS certificate predatarr serves has expired. Replace the files; predatarr loads them without a restart.".to_owned(),
                _ => "The TLS certificate predatarr serves ends within 14 days. Renew it; predatarr loads the new files without a restart.".to_owned(),
            },
        ),
    };
    Message {
        event: e.kind.as_str(),
        title,
        body,
        count,
        instance: instance.map(str::to_owned),
        urgent: e.kind.urgent(),
        link: origin.map(|o| {
            // The Usenet accounts are not on the page the indexers' are.
            let usenet = e.kind == Kind::AccountExpiring && e.detail.starts_with("usenet");
            let page = if usenet { "/settings/connections" } else { e.kind.page() };
            format!("{}{page}", o.trim_end_matches('/'))
        }),
        at,
    }
}

/// A test message, from the GUI's Test button.
pub fn test_message(origin: Option<&str>, at: i64) -> Message {
    Message {
        event: "test",
        title: "predatarr test".to_owned(),
        body: "This channel works.".to_owned(),
        count: 1,
        instance: None,
        urgent: false,
        link: origin.map(|o| o.trim_end_matches('/').to_owned()),
        at,
    }
}

/// Events waiting for the worker; past this, new ones are dropped (a count is lost, not memory).
const QUEUE: usize = 1024;
/// How long events of one kind are gathered into one message.
const GATHER: Duration = Duration::from_secs(60);
/// The shortest time between two messages of one kind and instance.
const GAP: i64 = 600;
/// How often the worker looks for gathered events that are due.
const TICK: Duration = Duration::from_secs(5);
/// How long a send may take, retries included.
pub const SEND_TIMEOUT: Duration = Duration::from_secs(30);

static SINK: OnceLock<mpsc::Sender<Event>> = OnceLock::new();

/// Note that `event` happened. Never blocks; a no-op before [`start`] and when the queue is full.
pub fn raise(event: Event) {
    if let Some(tx) = SINK.get() {
        let _ = tx.try_send(event);
    }
}

/// Everything a send needs besides the channel.
#[derive(Clone)]
pub struct Sender {
    pub db: SqlitePool,
    pub key: Arc<SecretKey>,
    pub http: HttpClient,
    /// `PREDATARR_PUBLIC_ORIGIN` plus the base path, for links.
    pub origin: Option<String>,
}

impl Sender {
    /// Sends `msg` on channel `row` and records the result on it. The error is a stable code.
    pub async fn send(&self, row: &db::ChannelRow, msg: &Message) -> Result<(), &'static str> {
        let result = match tokio::time::timeout(SEND_TIMEOUT, deliver::send(self, row, msg)).await {
            Ok(r) => r,
            Err(_) => Err("timeout"),
        };
        match result {
            Ok(()) => tracing::info!(channel = row.id, event = msg.event, "notification sent"),
            Err(code) => tracing::warn!(channel = row.id, event = msg.event, error = code, "notification failed"),
        }
        if let Err(e) = db::record(&self.db, row.id, result.err(), crate::now()).await {
            tracing::warn!(error = %e, "recording a notification result failed");
        }
        result
    }
}

struct Gathered {
    count: u32,
    since: tokio::time::Instant,
}

/// Starts the worker; once per process (later calls only log).
pub fn start(sender: Sender) {
    let (tx, rx) = mpsc::channel(QUEUE);
    if SINK.set(tx).is_err() {
        tracing::warn!("the notification worker was already started");
        return;
    }
    tokio::spawn(run(sender, rx));
}

async fn run(sender: Sender, mut rx: mpsc::Receiver<Event>) {
    let mut gathered: HashMap<Event, Gathered> = HashMap::new();
    let mut last_sent: HashMap<Event, i64> = HashMap::new();
    let mut outbox = Outbox::default();
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            got = rx.recv() => match got {
                Some(e) => {
                    let g = gathered.entry(e).or_insert(Gathered { count: 0, since: tokio::time::Instant::now() });
                    g.count = g.count.saturating_add(1);
                }
                None => return,
            },
            _ = tick.tick() => {
                let now = crate::now();
                let due: Vec<Event> = gathered
                    .iter()
                    .filter(|(e, g)| {
                        g.since.elapsed() >= GATHER && last_sent.get(*e).is_none_or(|&at| now - at >= GAP)
                    })
                    .map(|(e, _)| *e)
                    .collect();
                for e in due {
                    let Some(g) = gathered.remove(&e) else { continue };
                    last_sent.insert(e, now);
                    if let Err(err) = outbox.send(&sender, &e, g.count, now).await {
                        tracing::warn!(error = %err, "sending notifications failed");
                    }
                }
                if let Err(err) = outbox.resend(&sender, now).await {
                    tracing::warn!(error = %err, "sending notifications again failed");
                }
                last_sent.retain(|_, at| now - *at < GAP);
            }
        }
    }
}

/// The channels that want `kind`, enabled ones only.
pub fn wants(row: &db::ChannelRow, kind: Kind) -> bool {
    row.enabled && serde_json::from_str::<Vec<Kind>>(&row.events).is_ok_and(|k| k.contains(&kind))
}

/// Seconds until a message a channel could not take is sent again, after its first, second… failure.
const RETRY_AFTER: [i64; 4] = [60, 300, 1800, 7200];
/// Messages kept for another try, all channels together; the oldest go first.
const MAX_WAITING: usize = 100;

/// Failures that pass by themselves: the network, the receiver or a VPN was away. Anything else
/// (a refused login, a wrong address) needs a person, and the channel's card says so.
fn passes(code: &str) -> bool {
    matches!(code, "timeout" | "unreachable" | "busy" | "server_error")
}

struct Waiting {
    channel: i64,
    event: Event,
    msg: Message,
    failures: usize,
    due: i64,
}

/// Sends messages, and keeps those a channel could not take for a few more tries. What tells of an
/// outage is often raised while the way out is down too, and was lost for good after one try.
#[derive(Default)]
pub struct Outbox {
    waiting: Vec<Waiting>,
}

impl Outbox {
    /// Send `count` gathered events as one message to every channel that wants them.
    pub async fn send(&mut self, sender: &Sender, e: &Event, count: u32, now: i64) -> Result<(), sqlx::Error> {
        if e.kind == Kind::InstanceBack {
            // Told after this, "does not answer" would be wrong.
            self.waiting.retain(|w| !(w.event.kind == Kind::InstancePaused && w.event.instance_id == e.instance_id));
        }
        let channels: Vec<_> = db::list(&sender.db).await?.into_iter().filter(|r| wants(r, e.kind)).collect();
        if channels.is_empty() {
            return Ok(());
        }
        let instance = match e.instance_id {
            Some(id) => crate::db::library::get_instance(&sender.db, id).await?.map(|r| r.name),
            None => None,
        };
        let msg = message(e, count, instance.as_deref(), sender.origin.as_deref(), now);
        for row in &channels {
            if sender.send(row, &msg).await.is_err_and(passes) {
                self.keep(Waiting { channel: row.id, event: *e, msg: msg.clone(), failures: 1, due: 0 }, now);
            }
        }
        Ok(())
    }

    /// Try the messages again whose time has come. A channel that fails once more is left alone for
    /// this round, and one that is gone, switched off or no longer wants the kind loses its messages.
    pub async fn resend(&mut self, sender: &Sender, now: i64) -> Result<(), sqlx::Error> {
        if self.waiting.iter().all(|w| w.due > now) {
            return Ok(());
        }
        let channels: HashMap<i64, db::ChannelRow> =
            db::list(&sender.db).await?.into_iter().map(|r| (r.id, r)).collect();
        let mut down: HashSet<i64> = HashSet::new();
        for mut w in std::mem::take(&mut self.waiting) {
            let Some(row) = channels.get(&w.channel).filter(|r| wants(r, w.event.kind)) else { continue };
            if w.due > now || down.contains(&w.channel) {
                self.waiting.push(w);
                continue;
            }
            if sender.send(row, &w.msg).await.is_err_and(passes) {
                down.insert(w.channel);
                w.failures += 1;
                self.keep(w, now);
            }
        }
        Ok(())
    }

    /// Messages waiting for another try.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    fn keep(&mut self, mut w: Waiting, now: i64) {
        let Some(after) = RETRY_AFTER.get(w.failures - 1) else { return };
        w.due = now + after;
        self.waiting.push(w);
        if self.waiting.len() > MAX_WAITING {
            self.waiting.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_hold_counts_and_the_instance_name_only() {
        let e = Event::new(Kind::ItemsExhausted).instance(3);
        let m = message(&e, 4, Some("Sonarr"), Some("https://p.example/pdr/"), 99);
        assert_eq!(m.body, "4 items on Sonarr used every search attempt without a fix.");
        assert_eq!(m.link.as_deref(), Some("https://p.example/pdr/findings"));
        assert_eq!((m.event, m.count, m.urgent, m.at), ("items_exhausted", 4, false, 99));
        let one = message(&Event::new(Kind::DiscoveryProposed), 1, None, None, 1);
        assert_eq!((one.body.as_str(), one.link), ("Discovery found 1 title waiting for approval.", None));
        let fixed = |n| message(&Event::new(Kind::ItemsFixed), n, Some("Sonarr"), None, 1).body;
        assert_eq!(fixed(1), "1 item on Sonarr now meets the target.");
        assert_eq!(fixed(3), "3 items on Sonarr now meet the target.");
        let full = message(&Event::new(Kind::BackupFailed).detail("disk_full"), 1, None, None, 1);
        assert!(full.body.contains("disk is full") && full.urgent);
        let tf = message(&Event::new(Kind::LoginLocked).detail("two_factor"), 2, None, None, 1);
        assert_eq!(tf.body, "Two-factor codes were locked after repeated wrong codes (2 times).");
    }

    #[test]
    fn every_kind_has_words_and_a_page() {
        for k in Kind::ALL {
            let m = message(&Event::new(k), 2, Some("X"), Some("https://h"), 1);
            assert!(!m.title.is_empty() && !m.body.is_empty() && m.link.unwrap().starts_with("https://h/"));
            let json = serde_json::to_value(k).unwrap();
            assert_eq!(json, k.as_str());
        }
    }

    #[test]
    fn a_channel_wants_only_its_kinds_and_only_when_on() {
        let row = |events: &str, enabled| db::ChannelRow {
            id: 1,
            name: "n".into(),
            kind: "ntfy".into(),
            config_enc: vec![],
            summary: String::new(),
            events: events.into(),
            enabled,
            allow_http: false,
            proxy_id: None,
            proxy_url_enc: None,
            last_sent_at: None,
            last_error: None,
            last_error_at: None,
            created_at: 0,
            updated_at: 0,
        };
        assert!(wants(&row(r#"["backup_failed"]"#, true), Kind::BackupFailed));
        assert!(!wants(&row(r#"["backup_failed"]"#, false), Kind::BackupFailed));
        assert!(!wants(&row(r#"["usenet_back"]"#, true), Kind::BackupFailed));
        assert!(!wants(&row("not json", true), Kind::BackupFailed));
    }
}
