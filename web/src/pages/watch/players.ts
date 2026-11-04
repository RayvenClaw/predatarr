/**
 * Helpers to open the cast link (docs/specs/streaming.md §27) in a desktop player (§33): a playlist
 * file, a `vlc://` link and shell commands. The link is the same one the TV gets; nothing here makes
 * a second credential.
 */

/** A link is only ever put into a command or file if it is made of characters that need no quoting. */
const PLAIN = /^https?:\/\/[A-Za-z0-9._~:/?&=%@+,;-]+$/;

export const isPlainLink = (url: string) => PLAIN.test(url);

/** An M3U8 playlist file with one entry: players open it and fetch the stream. */
export function playlistText(url: string): string | null {
  return isPlainLink(url) ? `#EXTM3U\n#EXTINF:-1,predatarr stream\n${url}\n` : null;
}

/** `vlc://` is VLC's own scheme: the link follows it as it is. */
export function vlcLink(url: string): string | null {
  return isPlainLink(url) ? `vlc://${url}` : null;
}

/** The command line for a player; the link is quoted, though plain links need none. */
export function command(player: "vlc" | "mpv", url: string): string | null {
  return isPlainLink(url) ? `${player} '${url}'` : null;
}
