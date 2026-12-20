use super::common::*;

static TWEET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/[^/]+/status(?:es)?/(\d+)").unwrap());
const SYNDICATION_FEATURES: &str = "tfw_timeline_list:;tfw_follower_count_sunset:true;tfw_tweet_edit_backend:on;tfw_refsrc_session:on;tfw_fosnr_soft_interventions_enabled:on;tfw_show_birdwatch_pivots_enabled:on;tfw_show_business_verified_badge:on;tfw_duplicate_scribes_to_settings:on;tfw_use_profile_image_shape_enabled:on;tfw_show_blue_verified_badge:on;tfw_legacy_timeline_sunset:true;tfw_show_gov_verified_badge:on;tfw_show_business_affiliate_badge:on;tfw_tweet_edit_frontend:on";
const EMBED_ORIGIN: &str = "https://platform.twitter.com";

pub(super) fn tweet_id(url: &Url) -> Option<String> {
    TWEET_RE
        .captures(url.path())?
        .get(1)
        .map(|m| m.as_str().into())
}

fn js_number_to_string(value: f64) -> String {
    if value.abs() >= 1e21 {
        format!("{value:e}")
    } else {
        format!("{value}")
    }
}

fn logical_shr(value: i32, shift: u32) -> i32 {
    ((value as u32) >> shift) as i32
}

struct SignatureRandom {
    seed: i32,
}

impl SignatureRandom {
    fn new(id: &str) -> Self {
        let mut seed = 9i32;
        for byte in id.bytes() {
            seed = (seed ^ i32::from(byte)).wrapping_mul(9i32.pow(9));
        }
        seed ^= logical_shr(seed, 9);
        Self { seed }
    }

    fn next(&mut self) -> f64 {
        self.seed = self.seed.wrapping_add(0x6d2b79f5);
        let mut h = self.seed;
        h = (h ^ logical_shr(h, 15)).wrapping_mul(h | 1);
        h ^= h.wrapping_add((h ^ logical_shr(h, 7)).wrapping_mul(h | 61));
        ((h ^ logical_shr(h, 14)) as u32) as f64 / 4294967296.0
    }

    fn byte(&mut self) -> u32 {
        (self.next() * 256.0).floor() as u32
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        let value = (self.byte() as f64 * (hi - lo)) / 255.0 + lo;
        format!("{value:.2}").parse().unwrap()
    }
}

fn radix36_digit(digit: usize) -> char {
    char::from_digit(digit as u32, 36).unwrap()
}

fn double_to_base36(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let negative = value.is_sign_negative();
    let value = value.abs();
    let mut integer = value.floor();
    let mut fraction = value - integer;
    let next = f64::from_bits(value.to_bits() + 1);
    let mut delta = (0.5 * (next - value)).max(f64::from_bits(1));
    let mut fraction_digits = Vec::new();

    if fraction >= delta {
        fraction_digits.push('.');
        loop {
            fraction *= 36.0;
            delta *= 36.0;
            let digit = fraction as usize;
            fraction_digits.push(radix36_digit(digit));
            fraction -= digit as f64;

            if (fraction > 0.5 || (fraction == 0.5 && digit % 2 == 1)) && fraction + delta > 1.0 {
                while let Some(ch) = fraction_digits.pop() {
                    if ch == '.' {
                        integer += 1.0;
                        break;
                    }
                    let digit = ch.to_digit(36).unwrap() as usize;
                    if digit + 1 < 36 {
                        fraction_digits.push(radix36_digit(digit + 1));
                        break;
                    }
                }
                break;
            }
            if fraction < delta {
                break;
            }
        }
    }

    let mut integer_digits = Vec::new();
    while integer >= 1.0 {
        let remainder = integer % 36.0;
        integer_digits.push(radix36_digit(remainder as usize));
        integer = (integer - remainder) / 36.0;
    }
    if integer_digits.is_empty() {
        integer_digits.push('0');
    }

    let mut result = String::new();
    if negative {
        result.push('-');
    }
    result.extend(integer_digits.iter().rev());
    result.extend(fraction_digits);
    result
}

fn syndication_token(id: &str) -> String {
    let value = (id.parse::<f64>().unwrap_or_default() / 1e15) * std::f64::consts::PI;
    double_to_base36(value)
        .chars()
        .filter(|ch| *ch != '0' && *ch != '.')
        .collect()
}

fn syndication_signature(id: &str) -> Vec<(String, String)> {
    let mut random = SignatureRandom::new(id);
    let mut params = Vec::new();
    let mut index = 0usize;
    while (index as f64) < random.range(4.0, 10.0) {
        let name = double_to_base36(random.next());
        let name = name
            .trim_start_matches("0.")
            .chars()
            .take(6)
            .collect::<String>();
        let multiplier = random.byte();
        let product = id.parse::<f64>().unwrap_or_default() * f64::from(multiplier);
        let product_string = js_number_to_string(product);
        let product_string = product_string.split('e').next().unwrap_or("-1");
        let take = random.range(7.0, 15.0) as usize;
        let start = product_string.len().saturating_sub(take);
        let digits = &product_string[start..];
        let digits = if digits.is_empty() { "-1" } else { digits };
        let reversed = digits
            .chars()
            .rev()
            .filter(|ch| *ch != '0')
            .collect::<String>();
        let number = reversed.parse::<f64>().unwrap_or_default();
        let value = double_to_base36(number * std::f64::consts::PI).replacen('.', "8", 1);
        params.push((name, value));
        index += 1;
    }
    params
}

pub(super) async fn summarize(
    fetcher: &Summarizer,
    url: &Url,
    lang: Option<&str>,
) -> anyhow::Result<Summary> {
    let id = tweet_id(url).context("not a tweet")?;
    let mut api = Url::parse("https://cdn.syndication.twimg.com/tweet-result")?;
    api.query_pairs_mut()
        .append_pair("id", &id)
        .append_pair("token", &syndication_token(&id))
        .append_pair("features", SYNDICATION_FEATURES);
    if let Some(lang) = lang {
        api.query_pairs_mut().append_pair("lang", lang);
    }
    for (name, value) in syndication_signature(&id) {
        api.query_pairs_mut().append_pair(&name, &value);
    }
    let fetched = fetcher
        .fetch_text_with_origin(
            &api,
            None,
            "application/json",
            "Mozilla/5.0",
            EMBED_ORIGIN,
            true,
        )
        .await?;
    let tweet: Value = serde_json::from_str(&fetched.body)?;
    if js(&tweet, "id_str").is_none() {
        bail!("tweet payload was empty");
    }
    let user = tweet.get("user").cloned().unwrap_or(Value::Null);
    let mut text = js(&tweet, "text").unwrap_or_default();
    let media = tweet
        .get("mediaDetails")
        .or_else(|| tweet.get("media_details"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !media.is_empty() {
        let mut parts: Vec<_> = text.split_whitespace().collect();
        if parts.last().is_some_and(|part| part.starts_with("http")) {
            parts.pop();
        }
        text = parts.join(" ");
    }
    let photos: Vec<String> = media
        .iter()
        .filter_map(|m| js(m, "media_url_https"))
        .collect();
    let thumbnail = photos
        .first()
        .cloned()
        .or_else(|| js(&user, "profile_image_url_https"));
    let mut author = Map::new();
    put(&mut author, "name", user.get("name"));
    put(&mut author, "username", user.get("screen_name"));
    put(&mut author, "avatar", user.get("profile_image_url_https"));
    let mut stats = Map::new();
    put(&mut stats, "likes", tweet.get("favorite_count"));
    put(&mut stats, "replies", tweet.get("conversation_count"));
    put(&mut stats, "retweets", tweet.get("retweet_count"));
    let mut detail = Map::new();
    detail.insert("author".into(), author.into());
    detail.insert("stats".into(), stats.into());
    detail.insert("media".into(), Value::Array(media.clone()));
    let mut result = summary(
        url,
        Some(format!(
            "{} on X",
            js(&user, "name").unwrap_or_else(|| "Post".into())
        )),
    );
    result.description = (!text.is_empty()).then(|| clip(&normalize_spaces(&text), 300));
    result.icon = Some("https://abs.twimg.com/favicons/twitter.3.ico".into());
    result.thumbnail = thumbnail.clone();
    result.thumbnail_style = thumbnail.as_ref().map(|_| "summary_large_image".into());
    result.sitename = Some("X".into());
    result.sensitive = tweet
        .get("possibly_sensitive")
        .and_then(Value::as_bool)
        .unwrap_or_default();
    result.medias = (!photos.is_empty()).then_some(photos);
    result.extra = extra(detail.into_iter().collect());
    result.sanitize_urls();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_status_id() {
        let url = Url::parse("https://x.com/jack/status/20").unwrap();
        assert_eq!(tweet_id(&url).as_deref(), Some("20"));
        let legacy = Url::parse("https://twitter.com/jack/statuses/20").unwrap();
        assert_eq!(tweet_id(&legacy).as_deref(), Some("20"));
    }

    #[test]
    fn rejects_profile_urls() {
        assert!(tweet_id(&Url::parse("https://x.com/jack").unwrap()).is_none());
    }

    #[test]
    fn formats_javascript_base36_numbers() {
        assert_eq!(double_to_base36(6705.9637051079), "569.yoyminzm");
        assert_eq!(double_to_base36(279491.7904266159), "5znn.sge56vg");
        assert_eq!(double_to_base36(138.23007675795088), "3u.8a6glqmql");
    }

    #[test]
    fn derives_syndication_credentials() {
        let id = "2134574543725527046";
        assert_eq!(syndication_token(id), "569yoyminzm");
        assert_eq!(
            syndication_signature(id),
            vec![
                ("k45v2f".to_string(), "5znn8sge56vg".to_string()),
                ("dkbhsw".to_string(), "7cg9685aimd6".to_string()),
                ("qi9hjk".to_string(), "6y77k8mm79z".to_string()),
                ("m2p2gg".to_string(), "tj2v8qovk1im".to_string()),
                ("ahzjop".to_string(), "3u88a6glqmql".to_string()),
                ("92bmjm".to_string(), "eldc8imk201e".to_string()),
            ]
        );
    }
}
