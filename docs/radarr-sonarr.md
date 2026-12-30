# Radarr and Sonarr

predatarr works with Radarr 5 or newer and Sonarr 4 or newer, as many of each as you like. It reads their
library and asks them to search. It never deletes a movie, a series or a file.

Lidarr, Readarr, Chaptarr and Whisparr are connected the same way: [Music, books and Whisparr](more-apps.md).

## Connect one

**Instances → Add instance**: the address and the API key (in Radarr or Sonarr under *Settings → General*).
Then open the instance:

| Tab | What it is for |
|---|---|
| Overview | Sync and hunt status, their own health warnings, and the webhook, Bazarr and download client |
| Assignments | Which [target](targets.md) its items must meet |
| Settings | How much predatarr may search and when, and everything below that writes something |
| Preflight | What in Radarr's or Sonarr's own settings would block a fix, with a button to fix it |

A search only helps if Radarr or Sonarr take what it finds. So look at **Preflight** first: it lists quality
profiles that ignore the language, that do not allow upgrades, or that stop before your target is met. Such
findings are marked *Blocked* instead of being searched.

What predatarr writes into Radarr and Sonarr is off until you switch it on. *Propose* shows the plan on the
Preflight tab and writes nothing until you apply it. *Apply after every sync* keeps it up to date.

## Webhook

predatarr reads what changed every 15 minutes, and a new movie or series at the next full sync. With the webhook
(**Overview → Webhook**) it hears about it at once: a finding that an import fixed closes within seconds.

Give the address Radarr or Sonarr reach predatarr at, for example `http://predatarr:9797`. They test it when it is
saved, so it has to work. predatarr adds one connection of its own, `Webhook (predatarr)`, with a secret nobody
sees, and removes it when you switch the webhook off. A call only wakes predatarr; what changed is always read
back from Radarr or Sonarr. The regular reading goes on, so a lost call loses nothing.

## Language formats

A German release only wins in Radarr and Sonarr when a custom format scores it, and it replaces an English file
only when the profile's *Upgrade Until Custom Format Score* leaves room for it. With **Settings → Language
formats** predatarr takes care of both:

- one custom format per wanted language, `German Audio (predatarr)`, scored in exactly the profiles whose items
  want it. A profile that already scores the language through a format of yours is left alone.
- *Upgrade Until Custom Format Score* raised to what the target needs. On Radarr, a profile language that rejects
  the wanted one is set to *Any*. *Upgrades Allowed* is switched on only if you say so.

predatarr changes only its own formats and those few fields, and remembers what each field held. **Remove
predatarr's formats** puts back what nobody changed since.

## Delay for the wanted language

German releases often turn up hours after the English ones. Without a delay the English one is taken, and later
the German one is downloaded as well. With **Settings → Delay for the wanted language** predatarr keeps one delay
profile that makes Radarr or Sonarr wait (6 hours by default) for items whose target wants a language other than
English. A release that already scores the language goes through at once. If none comes, the best release is
taken as before.

The profile covers items with a tag from the Assignments tab. Items without one use the default delay profile,
which stays yours unless you allow a change. **Remove predatarr's delay** takes it all back.

## Health

predatarr reads the health checks of Radarr and Sonarr (their *System → Status*) and shows them on the instance's
Overview and on the Dashboard, with what each breaks. While they say that no indexer can search or that no
download client works, automatic searches wait, because they would lead to nothing. A hunt you start yourself
still goes out. Both can be switched off under **Settings → Hunting**.

## Subtitle files beside a movie

Radarr lists a subtitle file only if *Import Extra Files* is on and its extension is listed. If a target counts such
subtitles and Radarr does not, the Preflight tab offers **Fix this in Radarr**. It shows the two fields first,
changes nothing else, and can be undone.

## Propers and repacks

With *Propers and Repacks* set to prefer them, Radarr and Sonarr refuse a normal release for an item that has a
PROPER, whatever it scores. That also keeps out the release in your language. The Preflight tab says how many files
this holds back and can set it to *Do not Prefer*.

## Take it all back

**Detach** on the instance's page removes everything predatarr wrote there: indexer entries, webhook, language
formats, delay profile and changed settings. It shows the list first and pauses the instance afterwards. Do this
before you delete an instance or stop using predatarr. The command `predatarr detach` does the same without the web
interface ([configuration](configuration.md#commands)).

Specifications: [webhook](specs/arr-webhook.md), [language formats](specs/arr-language-formats.md),
[delay profiles](specs/arr-delay-profiles.md), [health](specs/arr-health.md),
[extra files](specs/arr-extra-files.md).
