## Before installing

**Does it replace Radarr and Sonarr?**
No. It needs at least one of them. They search, choose, download and import. predatarr decides what is worth searching and checks the result.

**Does it replace Prowlarr?**
For Newznab and Torznab indexers it can. Trackers that exist only as Prowlarr definitions have to stay there. See [Moving from Prowlarr](https://github.com/RayvenClaw/predatarr/wiki/Moving-from-Prowlarr).

**Do I have to move my indexers?**
No. Hunting works without it. [Language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles), the [release filter](https://github.com/RayvenClaw/predatarr/wiki/Release-filter) and the detection of languages nobody released need it.

**Does it work without Usenet?**
Yes. Hunting works with torrents as well. Only [streaming](https://github.com/RayvenClaw/predatarr/wiki/Streaming), the [NZB library](https://github.com/RayvenClaw/predatarr/wiki/NZB-library) and the checks of Usenet releases need a Usenet provider.

**Does it run on a Raspberry Pi or another ARM machine?**
There is no published image for ARM. Images are built for `linux/amd64`.

**Can it delete my files?**
It cannot delete movies, series or library files. An upgrade replaces the old file, as always in Radarr and Sonarr. Their recycle bin applies.

**Is it only for German?**
No. A target can ask for any language, and several.

**What does it cost my indexers?**
At the defaults, up to 20 searches an hour and 200 a day per instance. You can set both. A cache and shared RSS save more when the indexers go through predatarr.

## Using it

**Why does it search for something that is already good?**
Open the finding. It says rule by rule what falls short. Often the audio track has no language label, or *Use the \*arr's cutoff* is on and Radarr's quality cutoff is not met.

**Why does it find a German release, but Radarr does not take it?**
Usually because no custom format scores German in that quality profile. The [Preflight tab](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#preflight) says so, and [language formats](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#language-formats) fix it.

**Why are missing subtitles only reported?**
A search would download the whole file again. Connect [Bazarr](https://github.com/RayvenClaw/predatarr/wiki/Subtitles-with-Bazarr) to get only the subtitle, or choose *Search for a new release* if you want that.

**What is the difference between a target and a quality profile?**
The profile belongs to Radarr or Sonarr and decides what they download. The target belongs to predatarr and decides whether the result is what you want.

**Can I run it twice, for example with two Radarrs?**
One predatarr handles as many Radarr and Sonarr instances as you like. Two predatarrs cannot share one data folder.

**How do I stop using it?**
Use **Detach** on each instance's page first. It takes back everything predatarr wrote into Radarr and Sonarr. Then remove the container.

## Privacy

**What does it send out?**
It has no account and needs no service of its own. It talks to your Radarr, Sonarr, indexers and Usenet providers, and to public sources only for features that need them: the IMDb dataset and Wikidata for [titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles#where-the-titles-come-from), and the catalogs for [upcoming titles](https://github.com/RayvenClaw/predatarr/wiki/Upcoming-titles#if-your-network-only-lets-known-hosts-out).

**Are my keys safe?**
They are stored encrypted with your secret key and never shown again. Anyone who can read both the data folder and the secret key can read them.

## The project

**Was it written with AI?**
Much of it, yes. The [README](https://github.com/RayvenClaw/predatarr/blob/main/README.md#responsible-ai-disclosure) says what was reviewed by hand.

**What is the license?**
[GPL-3.0](https://github.com/RayvenClaw/predatarr/blob/main/LICENSE).

**How can I help?**
Ideas, bug reports and changes are welcome, see [Contributing](https://github.com/RayvenClaw/predatarr/blob/main/CONTRIBUTING.md).
