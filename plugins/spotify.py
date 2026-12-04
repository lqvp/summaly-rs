#!/usr/bin/env python3
import urllib.parse

from common import compact, empty_player, fail, fetch_json, iframe_allow, iframe_src, read_request, write_response

request = read_request()
url = request["url"]
parsed = urllib.parse.urlparse(url)
if parsed.hostname != "open.spotify.com":
    fail("not a Spotify URL")

oembed_url = "https://open.spotify.com/oembed?" + urllib.parse.urlencode({"url": url})
try:
    oembed = fetch_json(oembed_url, headers={"User-Agent": "Mozilla/5.0"})
except Exception as error:
    fail(f"failed to fetch Spotify oEmbed: {error}")

player_url = oembed.get("iframe_url") or iframe_src(oembed.get("html"))
path_parts = [part for part in parsed.path.split("/") if part]
entity_type = path_parts[0] if len(path_parts) >= 2 else None
entity_id = path_parts[1] if len(path_parts) >= 2 else None
thumbnail = oembed.get("thumbnail_url")

write_response(compact({
    "title": oembed.get("title"),
    "icon": "https://open.spotifycdn.com/cdn/images/favicon32.b64ecc03.png",
    "description": None,
    "thumbnail": thumbnail,
    "thumbnailStyle": "summary_large_image" if thumbnail else None,
    "sitename": oembed.get("provider_name") or "Spotify",
    "player": empty_player(
        player_url,
        oembed.get("width") if isinstance(oembed.get("width"), int) else None,
        oembed.get("height") if isinstance(oembed.get("height"), int) else None,
        iframe_allow(oembed.get("html")),
    ),
    "sensitive": False,
    "url": url,
    "medias": [thumbnail] if thumbnail else None,
    "extra": compact({
    "entity": compact({
        "type": entity_type,
        "id": entity_id,
    }),
    "thumbnailDetails": compact({
        "width": oembed.get("thumbnail_width"),
        "height": oembed.get("thumbnail_height"),
    }),
    }),
}))
