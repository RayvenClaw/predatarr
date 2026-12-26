// The Newznab indexer of probe.sh: the same releases for every movie search and every tv search. The
// probe shows only those of the item it asked for.
import http from "node:http";
// For the item whose file is a first release by the group OLD, without the German format's score.
const second = (name) => [
  `${name}.German.DL.1080p.BluRay.x264-PLAIN`,
  `${name}.German.DL.PROPER.1080p.BluRay.x264-PROPERGRP`,
  `${name}.PROPER.1080p.BluRay.x264-ENGPROPER`,
  `${name}.REPACK.1080p.BluRay.x264-OLD`,
  `${name}.REPACK.1080p.BluRay.x264-REPACKGRP`,
  `${name}.German.DL.PROPER.1080p.WEB-DL.H264-WEBGRP`,
  `${name}.German.DL.1080p.BluRay.REMUX.AVC-REMUXGRP`,
  `${name}.German.DL.PROPER.1080p.BluRay.REMUX.AVC-REMUXPROPER`,
];
const movie = [
  "The.Matrix.1999.German.DL.1080p.BluRay.x264-PLAIN",
  "The.Matrix.1999.German.DL.PROPER.1080p.BluRay.x264-PROPERGRP",
  "The.Matrix.1999.German.DL.REPACK.1080p.BluRay.x264-REPACKGRP",
  "The.Matrix.1999.1080p.BluRay.x264-ENGPLAIN",
  "The.Matrix.1999.German.DL.2160p.UHD.BluRay.x265-UHDGRP",
  "The.Matrix.1999.German.DL.720p.BluRay.x264-LOWGRP",
  "The.Matrix.1999.REAL.PROPER.1080p.BluRay.x264-REALGRP",
  ...second("The.Matrix.Reloaded.2003"),
];
const tv = [
  "Breaking.Bad.S01E01.German.DL.1080p.BluRay.x264-PLAIN",
  "Breaking.Bad.S01E01.German.DL.PROPER.1080p.BluRay.x264-PROPERGRP",
  "Breaking.Bad.S01E01.German.DL.REPACK.1080p.BluRay.x264-REPACKGRP",
  "Breaking.Bad.S01E01.1080p.BluRay.x264-ENGPLAIN",
  "Breaking.Bad.S01E01.German.DL.720p.BluRay.x264-LOWGRP",
  "Breaking.Bad.S01E01.REAL.PROPER.1080p.BluRay.x264-REALGRP",
  ...second("Breaking.Bad.S01E02"),
];
const item = (t, i, cat) => `<item><title>${t}</title><guid isPermaLink="true">http://mock:8080/details/${cat}-${i}</guid><link>http://mock:8080/dl/${cat}-${i}.nzb</link><pubDate>Mon, 01 Jan 2024 00:00:00 +0000</pubDate><category>x</category><enclosure url="http://mock:8080/dl/${cat}-${i}.nzb" length="6000000000" type="application/x-nzb"/><newznab:attr name="category" value="${cat}"/><newznab:attr name="size" value="6000000000"/></item>`;
const feed = (items) => `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel><title>mock</title><newznab:response offset="0" total="${items.length}"/>${items.join("")}</channel></rss>`;
const caps = `<?xml version="1.0" encoding="UTF-8"?><caps><server title="mock"/><limits max="100" default="100"/><searching><search available="yes" supportedParams="q"/><tv-search available="yes" supportedParams="q,season,ep,tvdbid"/><movie-search available="yes" supportedParams="q,imdbid,tmdbid"/></searching><categories><category id="2000" name="Movies"><subcat id="2040" name="HD"/></category><category id="5000" name="TV"><subcat id="5040" name="HD"/></category></categories></caps>`;
http.createServer((req, res) => {
  const u = new URL(req.url, "http://mock");
  const t = u.searchParams.get("t");
  console.log(req.url);
  res.setHeader("content-type", "application/xml");
  if (t === "caps") return res.end(caps);
  if (t === "movie" || (t === "search" && (u.searchParams.get("cat") || "").startsWith("2"))) return res.end(feed(movie.map((x, i) => item(x, i, 2040))));
  if (t === "tvsearch" || t === "search") return res.end(feed(tv.map((x, i) => item(x, i, 5040))));
  res.statusCode = 404; res.end("");
}).listen(8080);
