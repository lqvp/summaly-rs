#!/usr/bin/env python3
import re
import urllib.parse

from common import clip, compact, empty_player, fail, fetch_json, read_request, write_response

request = read_request()
url = request["url"]
parsed = urllib.parse.urlparse(url)
match = re.match(r"^/videos?/([A-Za-z0-9]+)", parsed.path)
if not match:
    fail("not an Iwara video URL")

video_id = match.group(1)
try:
    data = fetch_json(
        f"https://api.iwara.tv/video/{video_id}",
        headers={"User-Agent": "Discordbot"},
    )
except Exception as error:
    fail(f"failed to fetch Iwara video: {error}")
if data.get("message"):
    fail(f"Iwara API error: {data['message']}")

file_info = data.get("file") or {}
custom_thumbnail = data.get("customThumbnail") or {}
thumbnail_file_id = custom_thumbnail.get("id") or file_info.get("id")
thumbnail = (
    f"https://files.iwara.tv/image/thumbnail/{thumbnail_file_id}/thumbnail-{int(data.get('thumbnail') or 0):02d}.jpg"
    if thumbnail_file_id
    else None
)
if thumbnail and int(data.get("thumbnail") or 0) == 0:
    thumbnail = f"https://files.iwara.tv/image/thumbnail/{thumbnail_file_id}/thumbnail-00.jpg"

user = data.get("user") or {}
tags = data.get("tags") or []
embed_url = data.get("embedUrl")
write_response(compact({
    "title": data.get("title"),
    "icon": "https://www.iwara.tv/favicon.ico",
    "description": clip(data.get("body"), 300),
    "thumbnail": thumbnail,
    "thumbnailStyle": "summary_large_image" if thumbnail else None,
    "sitename": "Iwara",
    "player": empty_player(embed_url, None, None, ["autoplay", "encrypted-media", "fullscreen"] if embed_url else []),
    "sensitive": data.get("rating") == "ecchi",
    "url": url,
    "medias": [thumbnail] if thumbnail else None,
    "extra": compact({
    "author": compact({
        "name": user.get("name"),
        "username": user.get("username"),
        "url": f"https://www.iwara.tv/profile/{user.get('username')}" if user.get("username") else None,
    }),
    "video": compact({
        "id": data.get("id"),
        "slug": data.get("slug"),
        "width": file_info.get("width"),
        "height": file_info.get("height"),
        "durationSeconds": file_info.get("duration"),
        "rating": data.get("rating"),
        "private": data.get("private"),
        "unlisted": data.get("unlisted"),
    }),
    "stats": compact({
        "likes": data.get("numLikes"),
        "views": data.get("numViews"),
        "comments": data.get("numComments"),
    }),
    "tags": [tag.get("id") for tag in tags if tag.get("id")] or None,
    "tagDetails": tags or None,
    "createdAt": data.get("createdAt"),
    "updatedAt": data.get("updatedAt"),
    }),
}))
