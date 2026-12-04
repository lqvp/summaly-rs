#!/usr/bin/env python3
import urllib.parse

from common import clip, compact, extract_json_ld, fail, fetch_text, query_id, read_request, write_response

request = read_request()
url = request["url"]
parsed = urllib.parse.urlparse(url)
if parsed.path != "/view.php" or not query_id(url, "id"):
    fail("not a Nijie work URL")

try:
    html, final_url, _ = fetch_text(url, headers={"User-Agent": "Mozilla/5.0"})
except Exception as error:
    fail(f"failed to fetch Nijie page: {error}")

image_object = next(
    (item for item in extract_json_ld(html) if item.get("@type") == "ImageObject"),
    None,
)
if not image_object:
    fail("Nijie ImageObject was not found")

author = image_object.get("author") or {}
thumbnail = image_object.get("thumbnailUrl") or image_object.get("contentUrl")
content_url = image_object.get("contentUrl") or thumbnail
write_response(compact({
    "title": image_object.get("name"),
    "icon": "https://nijie.info/favicon.ico",
    "description": clip(image_object.get("description"), 300),
    "thumbnail": thumbnail,
    "thumbnailStyle": "summary_large_image" if thumbnail else None,
    "sitename": "ニジエ",
    "player": {"url": None, "width": None, "height": None, "allow": []},
    "sensitive": True,
    "url": final_url,
    "medias": [content_url] if content_url else None,
    "extra": compact({
    "author": compact({
        "name": author.get("name"),
        "url": author.get("sameAs"),
        "avatar": author.get("image"),
        "description": author.get("description"),
    }),
    "image": compact({
        "width": image_object.get("width"),
        "height": image_object.get("height"),
        "contentUrl": content_url,
        "thumbnailUrl": image_object.get("thumbnailUrl"),
        "datePublished": image_object.get("datePublished"),
        "dateModified": image_object.get("dateModified"),
        "interactionCount": image_object.get("interactionCount"),
    }),
    }),
}))
