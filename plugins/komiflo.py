#!/usr/bin/env python3
import re
import urllib.parse

from common import compact, fail, fetch_json, read_request, write_response

request = read_request()
url = request["url"]
parsed = urllib.parse.urlparse(url)
match = re.match(r"^/(?:#!/)?comics/(\d+)", parsed.path)
if not match:
    fail("not a Komiflo comic URL")

content_id = match.group(1)
try:
    data = fetch_json(
        f"https://api.komiflo.com/content/id/{content_id}",
        headers={"User-Agent": "Mozilla/5.0", "Referer": url},
    )
except Exception as error:
    fail(f"failed to fetch Komiflo content: {error}")

content = data.get("content") or {}
children = content.get("children") or []
first_child = children[0] if children else {}
named_images = content.get("named_imgs") or first_child.get("named_imgs") or {}
cover = named_images.get("cover") or {}
filename = cover.get("filename")
cdn_thumbs = content.get("cdn_thumbs") or first_child.get("cdn_thumbs") or "https://t.komiflo.com"
thumbnail = f"{cdn_thumbs}/346_mobile/{filename}" if filename else None

def content_title(item):
    data_value = item.get("data") or {}
    return data_value.get("title") or item.get("title")

write_response(compact({
    "title": content_title(content) or content_title(first_child),
    "icon": "https://komiflo.com/favicon.ico",
    "thumbnail": thumbnail,
    "thumbnailStyle": "summary_large_image" if thumbnail else None,
    "sitename": "Komiflo",
    "player": {"url": None, "width": None, "height": None, "allow": []},
    "sensitive": True,
    "url": url,
    "medias": [thumbnail] if thumbnail else None,
    "extra": compact({
    "comic": compact({
        "id": content.get("id"),
        "type": content.get("type"),
        "slug": content.get("slug"),
        "pageCount": content.get("page_count"),
        "published": content.get("published"),
        "likes": content.get("likes_count"),
        "comments": content.get("comments_count"),
        "childCount": len(children) if children else None,
    }),
    "cover": compact({
        "width": cover.get("width"),
        "height": cover.get("height"),
        "filename": filename,
    }) if cover else None,
    }),
}))
