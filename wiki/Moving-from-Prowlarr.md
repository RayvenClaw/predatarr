predatarr can replace Prowlarr for indexers that speak Newznab or Torznab. You can move step by step and keep both for as long as you like.

## Can all of mine move?

| Indexer | Can it move? |
|---|---|
| Usenet indexers (Newznab) | Yes |
| Torrent indexers with a Torznab address of their own | Yes |
| Trackers that exist only as a Prowlarr definition | No, keep them in Prowlarr |
| Anything behind FlareSolverr | No |

## Move

1. **Indexing → Indexers → Import from Prowlarr.** Enter Prowlarr's address and API key. predatarr reads the list and says which indexers can move.
2. Add those, and enter the API key of each. Take over the limits your indexer allows, too.
3. Link them to your instances. Check the categories: anime often needs its own.
4. **Indexing → Index sync**: enter the address, choose *Add and remove* or *Full*, look at the preview and sync.
5. Check **Indexers → Request log**. Searches from Radarr and Sonarr should appear there.
6. In Prowlarr, remove or disable the indexers you moved, and let it sync. Until you do, Radarr and Sonarr ask those indexers twice.

predatarr never touches Prowlarr's entries in Radarr and Sonarr. For indexers that stay in Prowlarr, change nothing.

## Things to know

- If you set *Multi Languages* on an indexer in Radarr or Sonarr, set [MULTi means](https://github.com/RayvenClaw/predatarr/wiki/Indexers#what-multi-means) in predatarr instead.
- Seed rules and the like that you set on Prowlarr's entries belong to those entries. Look through them before you remove any.

## Going back

1. Enable the indexers in Prowlarr again and let it sync.
2. Delete the two `(predatarr)` entries in Radarr and Sonarr after setting Index sync to *Off*. *Off* alone leaves them where they are.

**Detach** on the instance's page removes them too, but also everything else predatarr wrote there, and it pauses the instance.
