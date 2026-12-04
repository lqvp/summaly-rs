#!/usr/bin/env python3
import re
import urllib.parse

from common import clip, compact, empty_player, fail, fetch_json, read_request, write_response

request = read_request()
url = request["url"]
match = re.match(r"^/[^/]+/status(?:es)?/(\d+)", urllib.parse.urlparse(url).path)
if not match:
    fail("not an X status URL")

tweet_id = match.group(1)
endpoint = "https://cdn.syndication.twimg.com/tweet-result?" + urllib.parse.urlencode({
    "id": tweet_id,
    "lang": request.get("lang") or "en",
    # The syndication endpoint currently only requires a non-empty token value.
    "token": "x",
})
try:
    tweet = fetch_json(endpoint, headers={
        "Referer": "https://platform.twitter.com/embed/index.html",
        "User-Agent": "Mozilla/5.0 (compatible; summaly-rs/0.1)",
    })
except Exception as error:
    fail(f"failed to fetch tweet: {error}")

user = tweet.get("user") or {}
if not tweet.get("id_str") or not user:
    fail("tweet payload was empty")
text = tweet.get("text") or ""
media_entities = (tweet.get("entities") or {}).get("media") or []
if media_entities:
    indices = media_entities[0].get("indices") or []
    if indices and isinstance(indices[0], int):
        text = text[: indices[0]].rstrip()

photos = [photo.get("url") for photo in tweet.get("photos") or [] if photo.get("url")]
video = tweet.get("video") or {}
profile_image = user.get("profile_image_url_https")
if profile_image:
    profile_image = profile_image.replace("_normal.", ".")
thumbnail = video.get("poster") or (photos[0] if photos else None) or profile_image
screen_name = user.get("screen_name")

write_response(compact({
    "title": f"{user.get('name') or screen_name or 'Post'} on X",
    "icon": "https://abs.twimg.com/favicons/twitter.3.ico",
    "description": clip(text, 300) if text else None,
    "thumbnail": thumbnail,
    "thumbnailStyle": "summary_large_image" if thumbnail else None,
    "sitename": "X",
    "player": empty_player(),
    "sensitive": bool(tweet.get("possibly_sensitive")),
    "url": url,
    "medias": photos or None,
    "extra": compact({
    "author": compact({
        "name": user.get("name"),
        "username": screen_name,
        "url": f"https://x.com/{screen_name}" if screen_name else None,
        "avatar": profile_image,
        "verified": user.get("verified"),
        "blueVerified": user.get("is_blue_verified"),
    }),
    "createdAt": tweet.get("created_at"),
    "language": tweet.get("lang"),
    "stats": compact({
        "likes": tweet.get("favorite_count"),
        "replies": tweet.get("conversation_count"),
    }),
    "mediaDetails": compact({
        "photos": [
            compact({
                "url": photo.get("url"),
                "width": photo.get("width"),
                "height": photo.get("height"),
                "expandedUrl": photo.get("expandedUrl"),
            })
            for photo in tweet.get("photos") or []
        ] or None,
        "video": compact({
            "poster": video.get("poster"),
            "durationMs": video.get("durationMs"),
            "aspectRatio": video.get("aspectRatio"),
            "viewCount": video.get("viewCount"),
            "variants": video.get("variants"),
        }) if video else None,
    }),
    }),
}))
