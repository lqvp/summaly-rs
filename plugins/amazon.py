#!/usr/bin/env python3
"""Amazon product enrichment using the current product-page markup."""

import json
import re
import sys
from urllib.parse import urlparse

from common import (
    absolute_url,
    clip,
    compact,
    empty_player,
    fail,
    fetch_text,
    meta_map,
    normalize_text,
    parse_attributes,
    read_request,
    strip_html,
    write_response,
)

ASIN_RE = re.compile(r"/(?:dp|gp/product)/([A-Z0-9]{10})(?:[/?]|$)", re.I)
BROWSER_HEADERS = {
    "User-Agent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36",
    "Accept-Language": "ja-JP,ja;q=0.9,en-US;q=0.8,en;q=0.7",
}


def element_text(html, element_id):
    match = re.search(
        rf"<(?P<tag>\w+)\b[^>]*\bid=[\"']{re.escape(element_id)}[\"'][^>]*>(?P<body>.*?)</(?P=tag)>",
        html,
        re.I | re.S,
    )
    return normalize_text(strip_html(match.group("body"))) if match else None


def product_title(html):
    title = element_text(html, "productTitle")
    if title:
        return title
    match = re.search(
        r"<h1\b[^>]*\bid=[\"']title[\"'][^>]*>(.*?)</h1>",
        html,
        re.I | re.S,
    )
    return normalize_text(strip_html(match.group(1))) if match else None


def landing_image(html, base_url):
    match = re.search(r"<img\b[^>]*\bid=[\"']landingImage[\"'][^>]*>", html, re.I | re.S)
    if not match:
        return None, []
    attrs = parse_attributes(match.group(0))
    variants = []
    dynamic = attrs.get("data-a-dynamic-image")
    if dynamic:
        try:
            variants = sorted(
                (
                    {"url": url, "width": size[0], "height": size[1]}
                    for url, size in json.loads(dynamic).items()
                    if isinstance(size, list) and len(size) == 2
                ),
                key=lambda item: item["width"] * item["height"],
                reverse=True,
            )
        except (json.JSONDecodeError, TypeError, ValueError):
            variants = []
    selected = (
        attrs.get("data-old-hires")
        or (variants[0]["url"] if variants else None)
        or attrs.get("src")
    )
    return absolute_url(base_url, selected), variants


def integer(value):
    try:
        return int(value)
    except (TypeError, ValueError):
        return None


def main() -> None:
    req = read_request()
    parsed = urlparse(req["url"])
    asin_match = ASIN_RE.search(parsed.path)
    if not asin_match:
        fail("not an Amazon product URL")

    html, final_url, _ = fetch_text(req["url"], headers=BROWSER_HEADERS, timeout=15)
    if "captcha" in html[:20000].lower() and "landingImage" not in html:
        fail("Amazon returned a captcha page")

    meta = meta_map(html)
    title = product_title(html) or normalize_text(meta.get("og:title"))
    description = (
        element_text(html, "productDescription")
        or normalize_text(meta.get("description"))
        or normalize_text(meta.get("og:description"))
    )
    thumbnail, variants = landing_image(html, final_url)
    thumbnail = thumbnail or absolute_url(final_url, meta.get("og:image"))
    card = (meta.get("twitter:card") or "").lower()
    player_url = meta.get("twitter:player")
    width = integer(meta.get("twitter:player:width"))
    height = integer(meta.get("twitter:player:height"))

    write_response(
        compact(
            {
                "title": title,
                "icon": "https://www.amazon.com/favicon.ico",
                "description": clip(description, 300),
                "thumbnail": thumbnail,
                "thumbnailStyle": card if card in {"summary", "summary_large_image"} else None,
                "player": empty_player(
                    url=player_url,
                    width=width,
                    height=height,
                    allow=["fullscreen", "encrypted-media"] if player_url else [],
                ),
                "sitename": "Amazon",
                "medias": [thumbnail] if thumbnail else [],
                "extra": {
                    "product": {
                        "asin": asin_match.group(1).upper(),
                        "marketplace": (parsed.hostname or "").lower(),
                        "imageVariants": variants[:8],
                    }
                },
            }
        )
    )


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        print(f"Amazon plugin error: {error}", file=sys.stderr)
        sys.exit(1)
