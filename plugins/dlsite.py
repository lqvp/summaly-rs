#!/usr/bin/env python3
import gzip
import json
import re
import urllib.error
import urllib.parse
import urllib.request

from common import (
    USER_AGENT,
    absolute_url,
    compact,
    empty_player,
    extract_json_ld,
    fail,
    link_map,
    meta_map,
    normalize_text,
    read_request,
    write_response,
)

request = read_request()
original_url = request["url"]
parsed = urllib.parse.urlparse(original_url)
product_match = re.search(r"/product_id/([A-Z]{2}\d+)(?:\.html)?", parsed.path)
if not product_match:
    fail("not a DLsite product URL")
product_id = product_match.group(1)


def fetch_page(url):
    req = urllib.request.Request(url, headers={
        "User-Agent": USER_AGENT,
        "Accept-Language": request.get("lang") or "ja-JP",
    })
    try:
        with urllib.request.urlopen(req, timeout=15) as response:
            body = response.read()
            if response.headers.get("Content-Encoding", "").lower() == "gzip":
                body = gzip.decompress(body)
            return body.decode("utf-8", "replace"), response.geturl(), response.status
    except urllib.error.HTTPError as error:
        return None, url, error.code


html, final_url, status = fetch_page(original_url)
if status == 404 and "/announce/" in parsed.path:
    alternate = original_url.replace("/announce/", "/work/", 1)
    html, final_url, status = fetch_page(alternate)
elif status == 404 and "/work/" in parsed.path:
    alternate = original_url.replace("/work/", "/announce/", 1)
    html, final_url, status = fetch_page(alternate)

if not html or status != 200:
    fail(f"DLsite page returned HTTP {status}")

metas = meta_map(html)
json_ld = extract_json_ld(html)
product = next((item for item in json_ld if item.get("@type") == "Product"), {})
brand = product.get("brand") or {}
offers = product.get("offers") or {}
rating = product.get("aggregateRating") or {}
images = product.get("image") or []
if isinstance(images, str):
    images = [images]

canonical = next(
    (absolute_url(final_url, link.get("href")) for link in link_map(html) if link.get("rel") == "canonical"),
    final_url,
)
icon = next(
    (absolute_url(final_url, link.get("href")) for link in link_map(html) if "icon" in link.get("rel", "")),
    "https://www.dlsite.com/favicon.ico",
)
thumbnail = metas.get("og:image") or (images[0] if images else None)
title = product.get("name") or metas.get("og:title")
if title:
    title = re.sub(r"\s*\|\s*DLsite.*$", "", title).strip()
description = product.get("description") or metas.get("og:description") or metas.get("description")
service = urllib.parse.urlparse(final_url).path.split("/")[1] if urllib.parse.urlparse(final_url).path.split("/")[1:] else ""
sensitive = service not in {"home", "comic", "soft", "app", "ai"}

write_response(compact({
    "title": normalize_text(title),
    "icon": icon,
    "description": normalize_text(description),
    "thumbnail": thumbnail,
    "thumbnailStyle": "summary_large_image" if thumbnail else None,
    "sitename": "DLsite",
    "player": empty_player(),
    "sensitive": sensitive,
    "url": canonical or final_url,
    "medias": images or None,
    "extra": compact({
    "product": compact({
        "id": product.get("sku") or product_id,
        "service": service,
        "brand": compact({
            "name": brand.get("name"),
            "url": brand.get("url"),
        }),
        "price": compact({
            "currency": offers.get("priceCurrency"),
            "amount": int(offers["price"]) if str(offers.get("price", "")).isdigit() else None,
            "availability": offers.get("availability"),
        }),
        "rating": compact({
            "value": float(rating["ratingValue"]) if str(rating.get("ratingValue", "")).replace(".", "", 1).isdigit() else None,
            "count": int(rating["ratingCount"]) if str(rating.get("ratingCount", "")).isdigit() else None,
        }),
        "adultConsideration": product.get("hasAdultConsideration"),
        "alternateName": product.get("alternateName"),
    }),
    }),
}))
