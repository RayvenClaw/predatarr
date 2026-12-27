predatarr sits beside Radarr and Sonarr and keeps asking one question: does this file have what you want?

```mermaid
flowchart LR
    A[Radarr and Sonarr<br>library] -->|sync| B{Meets the<br>target?}
    B -->|yes| C[Done]
    B -->|no| D[Finding]
    D -->|within limits| E[Radarr or Sonarr<br>searches]
    E -->|grabs and imports| F[New file]
    F -->|judged again| B
```

## The loop

1. **Sync.** predatarr reads what changed in Radarr and Sonarr: files, their audio and subtitle tracks, quality and scores.
2. **Judge.** Each movie and episode is compared with its [target](https://github.com/RayvenClaw/predatarr/wiki/Targets). What falls short is a [finding](https://github.com/RayvenClaw/predatarr/wiki/Findings).
3. **Hunt.** Every 15 minutes it picks a few findings and asks Radarr or Sonarr to search. It picks those first that are likely to work and improve most.
4. **Follow.** It watches the download until it is imported, and judges the new file by the same target.
5. **Wait or stop.** If nothing was found it waits longer before the next try. If downloads keep not fixing it, it stops and says why.

## Who decides what

| Decision | Who makes it |
|---|---|
| What a good file has | You, in a target |
| Which title to search next | predatarr |
| Which release to download | Radarr or Sonarr, by their quality profiles and custom formats |
| Whether the new file is good | predatarr, by the tracks in the file |

This split matters. predatarr's target and Radarr's profile have to agree, or Radarr refuses the very file you want. The [Preflight tab](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#preflight) checks that, and [language formats](https://github.com/RayvenClaw/predatarr/wiki/Radarr-and-Sonarr#language-formats) can bring them into line for you.

## With predatarr between them and the indexers

If you also let predatarr [handle the indexers](https://github.com/RayvenClaw/predatarr/wiki/Indexers), every search passes through it:

```mermaid
flowchart LR
    R[Radarr or Sonarr] --> P[predatarr]
    P --> C{In the<br>cache?}
    C -->|yes| T
    C -->|no| I[Your indexers] --> T[Language titles<br>rename]
    T --> F[Release filter<br>drops rejects]
    F --> R
```

This is optional. Hunting works with Prowlarr or indexers entered in Radarr and Sonarr. But [language titles](https://github.com/RayvenClaw/predatarr/wiki/Language-titles), the [release filter](https://github.com/RayvenClaw/predatarr/wiki/Release-filter) and the knowledge of [which dubs were never released](https://github.com/RayvenClaw/predatarr/wiki/Hunting#languages-nobody-released) need it.

## What it writes, and when

predatarr changes nothing in Radarr or Sonarr's settings until you switch a feature on.

- Most features start by only showing: *Propose* waits for your approval, *Only record* lists what would have happened.
- It marks what it creates with `(predatarr)` and touches only that and the few fields you agreed to.
- **Detach** on an instance's page shows and takes back everything it wrote.
- It cannot delete movies, series or library files. An import replaces the current file like any upgrade in Radarr does.

The rules in full are in the [specification](https://github.com/RayvenClaw/predatarr/blob/main/docs/SPEC.md).
