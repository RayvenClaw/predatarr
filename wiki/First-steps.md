The *Get started* card on the Dashboard leads through the same steps. Nothing is searched until an instance has a target.

## 1. Connect Radarr or Sonarr

**Setup → Instances → Add instance.** Enter the address and the API key, which is under *Settings → General* in Radarr and Sonarr.

- Include the URL base if there is one, such as `https://radarr.example.com/radarr`.
- For an `http://` address, tick **Allow plain HTTP**.

Lidarr, Readarr, Chaptarr and Whisparr are added the same way. See [Music, books and Whisparr](https://github.com/RayvenClaw/predatarr/wiki/Music-books-and-Whisparr).

predatarr then reads the library. That takes a while the first time.

## 2. Make a target

**Upgrades → Targets → New target.** A target says what a good file has. A common one has two alternatives:

1. German audio
2. the original language with German subtitles

The live preview shows which of your movies and episodes would fall short, before you save. More under [Targets](https://github.com/RayvenClaw/predatarr/wiki/Targets), and ready-made ones in the [Recipes](https://github.com/RayvenClaw/predatarr/wiki/Recipes).

## 3. Assign it

**Instances → the instance → Assignments.** Choose a default target. Tags and series types can have others.

> [!NOTE]
> The hunt is on by default, so searches begin once the instance has a target. To look around first, switch off *Hunt for missing items and upgrades* under **Settings → Hunting** on the instance before you assign one.

## 4. Look at Preflight

**Instances → the instance → Preflight.** This is the step most worth your time. A search only helps if Radarr or Sonarr accept what it finds, and Preflight says where their settings would refuse it, such as a quality profile that does not allow upgrades or ignores the language. See [Radarr and Sonarr](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#preflight).

## 5. Check the first findings

**Upgrades → Findings.** Open a few rows and see whether you agree. If a file is marked wrong, look at [where the languages come from](https://github.com/RayvenClaw/predatarr/wiki/Findings#where-the-languages-come-from) before you let it go on.

## 6. Set the limits

**Instances → the instance → Settings → Hunting.** If you switched the hunt off, switch it on again here. The default limits are modest: 20 searches an hour and 200 a day. Set them to what your indexers allow. See [Hunting](https://github.com/RayvenClaw/predatarr/wiki/Hunting).

## 7. Before you leave it alone

- Snapshots of the database are taken every night. [Copy them to another disk](https://github.com/RayvenClaw/predatarr/wiki/Backups).
- Switch on a [notification](https://github.com/RayvenClaw/predatarr/wiki/Notifications-and-media-servers) for the things you want to know.
- Set up [two-factor sign-in or a passkey](https://github.com/RayvenClaw/predatarr/wiki/Users-and-sign-in).

## What to add next

Everything below is off until you switch it on, and most of it can first only show what it would do.

| To… | Use |
|---|---|
| rescue downloads that Radarr calls "no upgrade" | [Download queue](https://github.com/RayvenClaw/predatarr/wiki/Download-queue), on *Propose* |
| make Radarr and Sonarr prefer your language | [Language formats](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#language-formats) |
| spare your indexers | [Indexers](https://github.com/RayvenClaw/predatarr/wiki/Indexers) |
| find releases with translated titles | [Language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles) |
