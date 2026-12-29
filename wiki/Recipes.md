Setups for common wishes. Each says what to set and why. Swap in your own languages.

- [A dub, or else subtitles](#a-dub-or-else-subtitles)
- [A dub, with subtitles only as a stopgap](#a-dub-with-subtitles-only-as-a-stopgap)
- [Anime treated differently](#anime-treated-differently)
- [Both languages in one file](#both-languages-in-one-file)
- [French with MULTi releases](#french-with-multi-releases)
- [German releases with German titles](#german-releases-with-german-titles)
- [Wait for the dub instead of downloading twice](#wait-for-the-dub-instead-of-downloading-twice)
- [Only hunt at night](#only-hunt-at-night)
- [Leave some titles alone](#leave-some-titles-alone)
- [Send Usenet through a VPN](#send-usenet-through-a-vpn)
- [Share the player with the household](#share-the-player-with-the-household)

## A dub, or else subtitles

*German audio is best. The original with German subtitles is just as fine.*

| In the target | Set |
|---|---|
| Alternative 1 | Audio: any of *German* |
| Alternative 2 | Audio: any of *Original language*. Subtitles: any of *German* |
| Keep hunting until | Any alternative passes |

Then open the instance's **Preflight** tab. If it says that a profile ignores German, set **Settings → Language formats** to *Propose* and apply the plan. Without a score for German, Radarr sees no reason to take the dub.

## A dub, with subtitles only as a stopgap

Use the same target, but set *Keep hunting until* to **Alternative 1 passes**. Files with only subtitles are kept, and the hunt goes on. For titles that were never dubbed, let predatarr [learn which languages nobody released](https://github.com/RayvenClaw/predatarr/wiki/Hunting#languages-nobody-released), so it does not search for them forever.

## Anime treated differently

*Japanese with English subtitles for anime, English audio for everything else.*

1. Make a target *English*: audio any of *English*.
2. Make a target *Anime*: audio any of *Japanese*, subtitles any of *English*.
3. On the Sonarr instance, open **Assignments**. Set *English* as the default, and *Anime* for the series type **Anime**.

The series type is the one set per series in Sonarr. Radarr has none, so give anime films a tag there and add a tag rule.

## Both languages in one file

*Dual audio: German and the original.*

One alternative with audio **all of** *German* and *Original language*. Add a second alternative with only *German* if that is acceptable too.

## French with MULTi releases

1. Make a target with audio any of *French*.
2. Let your indexers go [through predatarr](https://github.com/RayvenClaw/predatarr/wiki/Indexers).
3. On each French indexer, set **Edit → MULTi means** to *Original language* and *French*.
4. Switch on [language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles) with French. RSS releases need them for *Original language* to work.

Radarr and Sonarr then count a MULTi release from there as French. Leave the setting empty on international indexers.

## German releases with German titles

1. Let your indexers go [through predatarr](https://github.com/RayvenClaw/predatarr/wiki/Indexers).
2. **Settings → Language titles**: pick *German*, and leave renaming at *Only record* for a few days.
3. Look at **Indexing → Language titles**, then switch to *Rename to the \*arr's title*.

## Wait for the dub instead of downloading twice

**Settings → Delay for the wanted language**: choose *Propose*, set *Minutes to wait*, and apply the plan on the Preflight tab. It needs a custom format that scores the language, so set up [language formats](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#language-formats) first. It covers items with an assignment tag. For all others, allow the change of the default delay profile.

## Only hunt at night

**Settings → Hunting → Schedule**: a window from 01:00 to 07:00, and your time zone. With few hours a day, the hourly limit decides how much gets done. At the default 20 searches an hour, six hours give 120.

## Leave some titles alone

| You want to | Do this |
|---|---|
| skip a group of titles | Tag them in Radarr or Sonarr, and add a tag rule set to *Skip (do not evaluate)* |
| skip one title or series | **Ignore** it from its finding |
| keep a file although it falls short | **Accept this file**. A new file is judged again. |
| stop only the subtitle hunt for it | Stop hunting that kind of problem, in the finding's details |

## Send Usenet through a VPN

1. **Settings → Connections → Proxies**: add the WireGuard `.conf` or OpenVPN `.ovpn` of your provider, and press **Test**.
2. Optionally add a second one and choose it as **Backup VPN** of the first.
3. Below the list, choose it for all **Usenet traffic**.

If the VPN fails, the traffic stops. It never goes out directly. This covers what predatarr itself fetches, not your download client. More under [Proxies and VPNs](https://github.com/RayvenClaw/predatarr/wiki/Proxies-and-VPNs).

## Share the player with the household

1. Set up the [player](https://github.com/RayvenClaw/predatarr/wiki/Player) and download releases to the [NZB library](https://github.com/RayvenClaw/predatarr/wiki/NZB-library).
2. **Settings → Users and keys**: add a user with the role **viewer**.

A viewer can watch what is on the server and nothing else. By default one person can run one stream and the server three. You can change both under the Usenet providers.
