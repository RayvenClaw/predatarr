/** Why the filter could not read a quality from a name (release-filter spec §5.3). */
export const QUALITY_UNREAD: Record<string, string> = {
  versions_differ: "Versions of Radarr and Sonarr read the name differently",
  no_source_no_resolution: "The name gives no quality that is known",
  too_long: "The name is too long",
  control_character: "The name has a control character",
  odd_character: "The name has a character programs read differently",
  reversed: "The name is written backwards",
};

/** Why it could not tell the languages (`language::Unsure`). */
export const LANGUAGES_UNKNOWN: Record<string, string> = {
  multi_setting_unknown: "The indexer's multi-language setting is not known",
  old_version: "This version of Radarr or Sonarr reads fewer languages",
  no_text: "The name says nothing about languages",
  readings_disagree: "The name can be read two ways",
  movie_name_language: "A word of the title reads as a language",
  episode_titles_unknown: "The episode titles are not known",
  episode_title_language: "An episode title reads as a language",
  no_item: "No library item to compare with",
  original_unknown: "The original language is not known",
};
