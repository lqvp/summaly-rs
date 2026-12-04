import gzip
import html as html_module
import json
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from html.parser import HTMLParser

USER_AGENT = "Mozilla/5.0 (compatible; summaly-rs/0.1; +https://github.com/lqvp/summaly-rs)"


def read_request():
    return json.load(sys.stdin)


def write_response(value):
    json.dump(value, sys.stdout, ensure_ascii=False, separators=(",", ":"))


def fail(message):
    print(message, file=sys.stderr)
    sys.exit(1)


def compact(value):
    result = {}
    for key, item in value.items():
        if isinstance(item, dict):
            item = compact(item)
        if item is not None and item != {} and item != []:
            result[key] = item
    return result


def empty_player(url=None, width=None, height=None, allow=None):
    return {
        "url": url,
        "width": width,
        "height": height,
        "allow": allow or [],
    }


def fetch(url, headers=None, timeout=15):
    request_headers = {"User-Agent": USER_AGENT}
    if headers:
        request_headers.update(headers)
    request = urllib.request.Request(url, headers=request_headers)
    with urllib.request.urlopen(request, timeout=timeout) as response:
        body = response.read()
        if response.headers.get("Content-Encoding", "").lower() == "gzip":
            body = gzip.decompress(body)
        return body, response.geturl(), response.headers


def fetch_text(url, headers=None, timeout=15):
    body, final_url, headers = fetch(url, headers=headers, timeout=timeout)
    content_type = headers.get("Content-Type", "")
    match = re.search(r"charset=([\w.-]+)", content_type, re.I)
    encoding = match.group(1) if match else "utf-8"
    try:
        return body.decode(encoding, "replace"), final_url, headers
    except LookupError:
        return body.decode("utf-8", "replace"), final_url, headers


def fetch_json(url, headers=None, timeout=15):
    body, _, _ = fetch(url, headers=headers, timeout=timeout)
    return json.loads(body.decode("utf-8"))


def clip(value, limit):
    if value is None:
        return None
    value = normalize_text(value)
    return value[:limit] + ("..." if len(value) > limit else "")


def normalize_text(value):
    if value is None:
        return None
    return re.sub(r"\s+", " ", html_module.unescape(str(value))).strip()


def strip_html(value):
    if value is None:
        return None
    value = re.sub(r"<br\s*/?>", "\n", value, flags=re.I)
    value = re.sub(r"<[^>]+>", "", value)
    return html_module.unescape(value).strip()


def parse_attributes(tag):
    return {
        match.group(1).lower(): html_module.unescape(match.group(3))
        for match in re.finditer(r"([\w:-]+)\s*=\s*(['\"])(.*?)\2", tag, re.S)
    }


def meta_map(html):
    result = {}
    for tag in re.findall(r"<meta\b[^>]*>", html, re.I | re.S):
        attrs = parse_attributes(tag)
        key = attrs.get("property") or attrs.get("name")
        if key and "content" in attrs:
            result[key.lower()] = attrs["content"]
    return result


def link_map(html):
    result = []
    for tag in re.findall(r"<link\b[^>]*>", html, re.I | re.S):
        result.append(parse_attributes(tag))
    return result


def extract_json_ld(html):
    values = []
    for text in re.findall(
        r"<script\b[^>]*type=['\"]application/ld\+json['\"][^>]*>(.*?)</script>",
        html,
        re.I | re.S,
    ):
        text = html_module.unescape(text).strip()
        if not text:
            continue
        try:
            value = json.loads(text, strict=False)
        except json.JSONDecodeError:
            continue
        if isinstance(value, list):
            values.extend(value)
        else:
            values.append(value)
    return values


def absolute_url(base, value):
    if not value:
        return None
    return urllib.parse.urljoin(base, html_module.unescape(value))


def iframe_src(html_fragment):
    match = re.search(r"<iframe\b[^>]*>", html_fragment or "", re.I | re.S)
    if not match:
        return None
    return parse_attributes(match.group(0)).get("src")


def iframe_allow(html_fragment):
    match = re.search(r"<iframe\b[^>]*>", html_fragment or "", re.I | re.S)
    if not match:
        return []
    attrs = parse_attributes(match.group(0))
    allow = [part.strip() for part in re.split(r"[;\s]+", attrs.get("allow", "")) if part.strip()]
    if "allowfullscreen" in attrs and "fullscreen" not in allow:
        allow.append("fullscreen")
    ignored = {"accelerometer", "gyroscope"}
    return [item for item in allow if item not in ignored]


def query_id(url, name):
    values = urllib.parse.parse_qs(urllib.parse.urlparse(url).query).get(name)
    return values[0] if values else None
