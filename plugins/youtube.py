#!/usr/bin/env python3
import json
import re
import urllib.parse

from common import (
    clip,
    compact,
    empty_player,
    fail,
    fetch_json,
    fetch_text,
    iframe_allow,
    iframe_src,
    read_request,
    write_response,
)

request = read_request()
url = request["url"]
parsed = urllib.parse.urlparse(url)
host = parsed.hostname or ""
is_youtube = host == "youtu.be" or host.endswith("youtube.com") and re.match(r"^/(watch|shorts|playlist|v|embed)(?:/|$)", parsed.path)
if not is_youtube:
    fail("not a YouTube content URL")

oembed_url = "https://www.youtube.com/oembed?" + urllib.parse.urlencode({"url": url})
try:
    oembed = fetch_json(oembed_url, headers={"User-Agent": "Mozilla/5.0"})
except Exception as error:
    fail(f"failed to fetch YouTube oEmbed: {error}")
if oembed.get("type") not in {"video", "rich"}:
    fail("unsupported YouTube oEmbed type")

player_url = oembed.get("iframe_url") or iframe_src(oembed.get("html"))
allow = iframe_allow(oembed.get("html"))
width = oembed.get("width") if isinstance(oembed.get("width"), int) else None
height = oembed.get("height") if isinstance(oembed.get("height"), int) else None

video_details = {}
watch_url = url
if host == "youtu.be":
    video_id = parsed.path.strip("/").split("/")[0]
    watch_url = f"https://www.youtube.com/watch?v={video_id}"
elif parsed.path.startswith("/shorts/"):
    video_id = parsed.path.split("/")[2]
    watch_url = f"https://www.youtube.com/watch?v={video_id}"

try:
    html, _, _ = fetch_text(watch_url, headers={
        "User-Agent": "Mozilla/5.0",
        "Accept-Language": request.get("lang") or "en",
    })
    marker = html.find("ytInitialPlayerResponse")
    if marker >= 0:
        start = html.find("{", marker)
        player_response, _ = json.JSONDecoder().raw_decode(html[start:])
        video_details = player_response.get("videoDetails") or {}
except Exception:
    video_details = {}

thumbnail = oembed.get("thumbnail_url")
description = video_details.get("shortDescription")
write_response(compact({
    "title": oembed.get("title") or video_details.get("title"),
    "icon": "https://www.youtube.com/favicon.ico",
    "description": clip(description, 300),
    "thumbnail": thumbnail,
    "thumbnailStyle": "summary_large_image" if thumbnail else None,
    "sitename": oembed.get("provider_name") or "YouTube",
    "player": empty_player(player_url, width, height, allow),
    "sensitive": False,
    "url": url,
    "medias": [thumbnail] if thumbnail else None,
    "extra": compact({
    "author": compact({
        "name": oembed.get("author_name") or video_details.get("author"),
        "url": oembed.get("author_url"),
        "channelId": video_details.get("channelId"),
    }),
    "video": compact({
        "id": video_details.get("videoId"),
        "durationSeconds": int(video_details["lengthSeconds"]) if str(video_details.get("lengthSeconds", "")).isdigit() else None,
        "viewCount": int(video_details["viewCount"]) if str(video_details.get("viewCount", "")).isdigit() else None,
        "keywords": video_details.get("keywords"),
        "isLive": video_details.get("isLiveContent"),
    }),
    "thumbnailDetails": compact({
        "width": oembed.get("thumbnail_width"),
        "height": oembed.get("thumbnail_height"),
    }),
    }),
}))
