import type { ReactNode } from "react";
import { HelpTerms } from "../components/ui";

/**
 * "How this page works" for the pages whose words need explaining, in the user's terms. It is
 * always folded when a page opens (`PageHelp`); `id` only names the page's help.
 */
export const HELP: Record<string, { id: string; content: ReactNode }> = {
  findings: {
    id: "findings",
    content: (
      <>
        <p>
          After every sync predatarr checks each movie and episode against its target, the languages
          and quality you asked for. Each gets one status:
        </p>
        <HelpTerms
          terms={[
            [
              "Below target",
              "It has a file, but the file lacks an audio or subtitle language, or quality.",
            ],
            ["No file", "The *arr monitors it but has no file yet."],
            [
              "Can't tell",
              "The *arr does not know the file's languages yet; predatarr asks it to rescan.",
            ],
            ["Meets target", "Nothing to do."],
            ["Ignored", "You chose to leave it alone."],
            [
              "Skipped",
              "Unmonitored, not released yet, set to be skipped by a tag, or no target picked for it.",
            ],
          ]}
        />
        <p>
          <strong>Blocked</strong> on a row means a fix cannot work right now: a setting in the *arr
          stops it, or no release in the wanted language exists. Open the row to see which; the
          instance's Preflight tab lists the settings.
        </p>
        <p>
          predatarr hunts for fixes by itself, within the limits on the instance's Settings tab. One
          search is one movie or episode, or one whole season; a rescan counts as none. Open a row
          to see why it misses and what was tried; tick rows to hunt them now or ignore them.
        </p>
        <p>The Hunt column says how far the hunt for an item has come:</p>
        <HelpTerms
          terms={[
            ["Idle", "No hunt is under way."],
            ["Queued", "Waiting for its turn in a cycle."],
            ["Search sent", "The *arr was asked to search."],
            ["Searched", "The search ended; predatarr looks for a grab."],
            ["Grabbed", "The *arr grabbed a release and is downloading it."],
            ["Imported", "The release was imported and is being checked."],
            ["Resolved", "It meets its target now."],
            ["Cooldown", "Waiting before the next try."],
            ["Stalled", "A grabbed release was not imported in time."],
            ["Given up", "Too many tries. It is tried again after a while, or after Reset."],
            [
              "Upgrade loop",
              "Imports keep leaving it below target, so it rests. Open the row to see why.",
            ],
          ]}
        />
      </>
    ),
  },
  targets: {
    id: "targets",
    content: (
      <>
        <p>
          A target describes a good file: which audio and subtitle languages it needs, and its
          quality. For example: English audio, or else Japanese audio with English subtitles.
        </p>
        <ul>
          <li>
            A target holds one or more <strong>alternatives</strong>. A file is fine if any one of
            them passes; predatarr hunts for the first one, so put the one you like best on top.
          </li>
          <li>
            An instance uses a target once you pick it there: Instances → the instance →
            Assignments. Tags in the *arr can choose a different target for some items.
          </li>
          <li>
            The editor's preview shows how the items of one instance, or all, would fare if this
            target applied to them, assigned or not.
          </li>
        </ul>
      </>
    ),
  },
  instances: {
    id: "instances",
    content: (
      <>
        <p>
          An instance is one server of Radarr, Sonarr, Lidarr, Readarr, Chaptarr or Whisparr.
          predatarr reads its library, checks every file against a target, and asks it to search
          when a file falls short. It never deletes movies, series or files.
        </p>
        <ol>
          <li>Add it with its address and API key (in the *arr under Settings → General).</li>
          <li>On its Assignments tab, pick the target its items should meet.</li>
          <li>
            Its Preflight tab lists settings in the *arr that would block a fix, such as a quality
            profile that ignores the language.
          </li>
          <li>Its Settings tab sets how many searches predatarr may send, and when.</li>
        </ol>
      </>
    ),
  },
  instance: {
    id: "instance",
    content: (
      <HelpTerms
        terms={[
          [
            "Overview",
            "Sync and hunt status, the *arr's own health warnings, and optional Bazarr and webhook.",
          ],
          ["Assignments", "Which target the items must meet: a default one, and others per tag."],
          [
            "Settings",
            "How much predatarr may search and when, and the optional extras. Saved with one button.",
          ],
          ["Preflight", "What in the *arr's own settings blocks a fix, and the button to fix it."],
          [
            "Pause or disable",
            "Pause stops syncs, hunts and queue scans. Disable also drops the instance's language titles and release filter.",
          ],
        ]}
      />
    ),
  },
  downloads: {
    id: "downloads",
    content: (
      <>
        <p>
          Sometimes a download finishes and the *arr will not import it ("Not an upgrade"), or a
          download fails or stalls and blocks the queue. predatarr checks each one against the
          item's target and proposes what to do:
        </p>
        <HelpTerms
          terms={[
            ["Import", "Only when the file is provably better and loses nothing you asked for."],
            ["Remove", "Failed or stalled downloads, so predatarr's own hunt can look again."],
          ]}
        />
        <p>
          Approve or dismiss each proposal. This is off until you switch it on per instance
          (Settings → Download manager); there, Automatic lets predatarr act without asking, within
          a daily limit.
        </p>
      </>
    ),
  },
  upcoming: {
    id: "upcoming",
    content: (
      <>
        <p>
          Announced anime, series and movies that match your discovery rules. Tick what you want and
          add it to Sonarr or Radarr, or reject the rest. A sequel of a series you already have
          becomes "monitor the new season" instead of a new series.
        </p>
        <p>Rules set to add automatically skip this list; what they added shows under Added.</p>
      </>
    ),
  },
  discovery: {
    id: "discovery",
    content: (
      <>
        <p>
          A rule belongs to one catalog: anime from AniList, series from TVmaze or movies from
          Wikidata. It picks titles there by genre, popularity and more, and says what happens to a
          match:
        </p>
        <HelpTerms
          terms={[
            ["Propose", "It waits on Upcoming for you to tick it. Best to start with."],
            [
              "Add",
              "It goes to Sonarr or Radarr at once, within the limits under Settings on this page.",
            ],
          ]}
        />
        <p>
          predatarr only adds and monitors; it never deletes or unmonitors anything in Sonarr or
          Radarr.
        </p>
      </>
    ),
  },
  indexers: {
    id: "indexers",
    content: (
      <>
        <p>
          Optional: predatarr can take over from Prowlarr. It keeps your Newznab and Torznab
          indexers and their keys, answers Radarr's and Sonarr's searches from a cache, and asks an
          indexer only when it must, so daily limits last longer.
        </p>
        <ol>
          <li>Add an indexer here, or import the list from Prowlarr.</li>
          <li>Link it to the instances that should use it.</li>
          <li>
            On Index sync, let predatarr put one entry into each *arr that points at predatarr.
          </li>
        </ol>
      </>
    ),
  },
  sync: {
    id: "index-sync",
    content: (
      <ul>
        <li>
          Each *arr gets one entry per protocol, such as "Torrent indexers (predatarr)", however
          many indexers you linked. predatarr asks all of them behind it.
        </li>
        <li>The address is how the *arr reaches predatarr, for example http://predatarr:9797.</li>
        <li>
          predatarr changes only entries it made. Others, such as Prowlarr's, are listed and left
          alone.
        </li>
      </ul>
    ),
  },
};
