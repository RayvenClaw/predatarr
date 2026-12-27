predatarr works with Radarr 5 or newer and Sonarr 4 or newer, as many of each as you like.

## Connect one

**Setup → Instances → Add instance**: the address, and the API key from *Settings → General* in Radarr or Sonarr. Then open the instance:

| Tab | What it is for |
|---|---|
| Overview | Sync and hunt status, health warnings, webhook, Bazarr and download client |
| Assignments | Which [target](https://github.com/RayvenClaw/predatarr/wiki/Targets) its items must meet |
| Settings | Limits, and everything that writes into Radarr or Sonarr |
| Preflight | What in their settings would block a fix |

## Preflight

A search helps only if Radarr or Sonarr take what it finds. Preflight checks every quality profile against every language your targets ask for.

| It says | What to do |
|---|---|
| Upgrades are disabled | Switch on *Upgrades Allowed* in the profile |
| The profile ignores the language | Score the language with a custom format, or let [language formats](#language-formats) do it |
| The cutoff is below the target | Raise *Upgrade Until* in the profile to at least the target's resolution |
| Video files are not analysed | Switch on *Analyse video files* under Media Management, then rescan |
| Extra files are not imported | [Let predatarr switch it on](#subtitle-files-beside-a-movie) |
| Propers are preferred | Set *Propers and Repacks* to *Do not Prefer*. Otherwise a PROPER keeps out the release in your language, whatever it scores. |

Findings that cannot be fixed because of this are marked *Blocked* and are not searched.

## Language formats

A German release wins in Radarr and Sonarr only when a custom format scores it. It replaces an English file only when *Upgrade Until Custom Format Score* leaves room for it. **Settings → Language formats** takes care of both:

- It keeps one custom format per wanted language, such as `German Audio (predatarr)`, scored in the profiles whose items want it.
- It raises *Upgrade Until Custom Format Score* to what the target needs.
- On Radarr, it sets a profile language that rejects the wanted one to *Any*.
- It switches *Upgrades Allowed* on only if you say so.

Choose *Propose, apply by hand* first. The plan then appears on the Preflight tab, and nothing is written until you apply it. *Apply after every sync* keeps it up to date.

> [!NOTE]
> The score has to be higher than your other custom formats' for the language to win. Set it under *Score of the most wanted language*.

A profile that already scores the language through a format of yours is left alone.

## Delay for the wanted language

Dubbed releases often appear hours after the English one. **Settings → Delay for the wanted language** makes Radarr or Sonarr wait, 6 hours by default, for items whose target wants a language other than English. A release that already scores the language goes through at once. If none comes, the best release is taken as before.

It covers items with a tag from the Assignments tab. Items without one use the default delay profile, which stays yours unless you allow the change.

## Webhook

Without it, predatarr reads changes every 15 minutes. With **Overview → Webhook** it hears about an import within seconds. Give the address at which Radarr or Sonarr reach predatarr, such as `http://predatarr:9797`. They test it when it is saved, so it has to work.

## Subtitle files beside a movie

Radarr lists subtitle files only if *Import Extra Files* is on and their extension is listed. If your target counts such files, the Preflight tab offers **Fix this in Radarr**. It shows both fields first and can be undone.

## Health

predatarr shows the health warnings of Radarr and Sonarr on the instance and the Dashboard. While they report that no indexer can search or no download client works, automatic searches wait.

## Take it all back

**Detach** on the instance's page lists everything predatarr wrote there, then removes it and pauses the instance. Do this before you delete an instance or stop using predatarr.
