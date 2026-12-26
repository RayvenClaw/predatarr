# Release filter

On a library that is hunted for upgrades, Radarr and Sonarr reject most of what an indexer returns: the wrong
quality, too low a custom-format score, or no better than the file already there. predatarr knows each
instance's quality profiles, custom formats and files, so for indexers that go [through it](indexers.md) it can
drop those releases before they arrive.

What it removes:

- a **quality** the profile does not allow;
- a **custom-format score** that cannot reach the profile's minimum;
- a **size** outside the instance's limits for that quality (Settings → Quality) and the length of the movie or
  episodes, or over the largest size in its indexer settings;
- a title without the **required** or with the **ignored words** of a release profile;
- a release that is **no upgrade** for the item's file by the rules of Radarr or Sonarr (this has its own
  switch, because such releases then disappear from their interactive search too).

**Only when sure.** Every check answers yes, no or unknown, and only a sure "no" removes a release. What
predatarr cannot read passes. For RSS, a release goes only when every quality profile in use rejects it.
For RSS, the size
limits of a quality and release profiles with tags count only when predatarr finds the movie or series by the
release's title, which needs the instance's language titles switched on.
Names are read by Radarr's and Sonarr's own rules. Their versions differ in places, so only what yours and
every later one read alike counts as sure, which is checked against the real programs.

The cache keeps what the indexer sent. Each instance gets its own filtered copy, so a changed profile applies at
the next request.

## Switch it on

**Instances → the instance → Settings → Release filter.** Start with *Only record what would be removed*, look at
**Indexing → Release filter** for a while, and then choose *Remove them*. The page shows what was judged and removed
per day and why, and the conditions of your custom formats it cannot judge. Each search in the
[request log](indexers.md#what-did-sonarr-get-and-why) also says what became of every release.

Custom formats are regular expressions written for .NET. One that does not work here is reported, and one that
takes too long is switched off until the next sync.

The rules in full: [specs/release-filter.md](specs/release-filter.md).
