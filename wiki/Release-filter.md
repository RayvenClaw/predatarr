In a library that is hunted for upgrades, Radarr and Sonarr reject most of what an indexer returns. predatarr knows their profiles, formats and files. So for indexers that go [through it](https://github.com/RayvenClaw/predatarr/wiki/Indexers), it can drop those releases before they arrive.

## What it removes

- a **quality** the profile does not allow
- a **custom-format score** that cannot reach the profile's minimum
- a **size** outside the limits
- titles that a **release profile** refuses by its required or ignored words
- releases that are **no upgrade** for the current file. This has its own switch.

**Only when sure.** Each check answers yes, no or unknown, and only a sure "no" removes a release. What predatarr cannot read passes.

## Switch it on

1. **Instances → the instance → Settings → Release filter**: set *Releases the instance would reject* to **Only record what would be removed**.
2. Watch **Indexing → Release filter** for a while. It shows what would go and why, and which custom formats it cannot judge.
3. When you agree, choose **Remove them**.

A changed profile applies at the next request.

> [!NOTE]
> With *Also remove releases that are no upgrade* on, those releases also disappear from the interactive search in Radarr and Sonarr.

## RSS releases

An RSS feed is not about one title, so a release goes only when **every** profile in use rejects it. One permissive profile keeps most of the feed. With [language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles) on, *RSS releases that name a library item* can judge a release by that item's profile alone, when its name can only mean that one. It too starts at *Only record*.

## Why is a release missing?

Open the search in **Indexers → Request log**. It says for each release whether it was sent, renamed or filtered out, and by which rule.
