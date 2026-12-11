use crate::{
    config::{Config, parse_bool},
    scrape::{Summarizer, valid_lang},
};
use serde_json::json;
use worker::*;

const DEFAULT_CACHE_TTL: u32 = 604_800;
const DEFAULT_ERROR_CACHE_TTL: u32 = 3_600;

#[event(fetch)]
pub async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let method = req.method();
    if !matches!(method, Method::Get | Method::Head) {
        return Response::error("Method Not Allowed", 405);
    }
    let head_only = method == Method::Head;
    if !matches!(req.path().as_str(), "/" | "/url") {
        return Response::error("Not Found", 404);
    }

    let request_url = req.url()?;
    let mut target = None;
    let mut lang = None;
    for (key, value) in request_url.query_pairs() {
        match key.as_ref() {
            "url" if target.is_none() => target = Some(value.into_owned()),
            "lang" if lang.is_none() => lang = Some(value.into_owned()),
            _ => {}
        }
    }
    let Some(target) = target.filter(|value| !value.is_empty()) else {
        return Response::error("url is required", 400);
    };
    let lang = valid_lang(lang.as_deref()).map(str::to_string);

    let cache_enabled = env_string(&env, "SUMMALY_CACHE")
        .and_then(|value| parse_bool(&value).ok())
        .unwrap_or(true);
    let cache_ttl = env_string(&env, "SUMMALY_CACHE_TTL")
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_CACHE_TTL);
    let error_cache_ttl = env_string(&env, "SUMMALY_ERROR_CACHE_TTL")
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_ERROR_CACHE_TTL);
    let cache_key = cache_key(&target, lang.as_deref());
    let cache = Cache::open("summaly-rs".to_string()).await;

    if cache_enabled && let Some(cached) = cache.get(cache_key.clone(), true).await? {
        let cached_status = cached
            .headers()
            .get("x-summaly-cache-status")?
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or_else(|| cached.status_code());
        let headers = cached.headers().clone();
        let _ = headers.delete("x-summaly-cache-status");
        headers.set("x-summaly-cache", "HIT")?;
        let (builder, body) = cached.into_parts();
        let response = builder
            .with_status(cached_status)
            .with_headers(headers)
            .body(body);
        return finish_response(response, head_only);
    }

    let config = worker_config(&env);
    let summarizer =
        Summarizer::new(config).map_err(|error| Error::RustError(error.to_string()))?;
    let mut response = match summarizer.summarize(&target, lang.as_deref()).await {
        Ok(summary) => {
            let max_age = summary.cache_max_age.unwrap_or(cache_ttl);
            let mut response = Response::from_json(&summary)?;
            response
                .headers_mut()
                .set("cache-control", &format!("public, max-age={max_age}"))?;
            response
        }
        Err(error) => {
            console_error!(
                "{}",
                json!({"message": "summary failed", "error": error.to_string()})
            );
            let mut response = Response::error("error", 422)?;
            response.headers_mut().set(
                "cache-control",
                &format!("public, max-age={error_cache_ttl}"),
            )?;
            response
        }
    };
    let _ = response.headers_mut().set("x-summaly-cache", "MISS");

    if cache_enabled {
        let response_status = response.status_code();
        match response.cloned() {
            Ok(mut cache_response) => {
                let marked = response_status == 200
                    || cache_response
                        .headers_mut()
                        .set("x-summaly-cache-status", &response_status.to_string())
                        .is_ok();
                if marked {
                    if response_status != 200 {
                        cache_response = cache_response.with_status(200);
                    }
                    if let Err(error) = cache.put(cache_key, cache_response).await {
                        console_warn!(
                            "{}",
                            json!({"message": "cache put failed", "error": error.to_string()})
                        );
                    }
                } else {
                    console_warn!(
                        "{}",
                        json!({"message": "cache response status could not be marked"})
                    );
                }
            }
            Err(error) => {
                console_warn!(
                    "{}",
                    json!({"message": "cache clone failed", "error": error.to_string()})
                );
            }
        }
    }

    finish_response(response, head_only)
}

fn finish_response(response: Response, head_only: bool) -> Result<Response> {
    if !head_only {
        return Ok(response);
    }
    let status = response.status_code();
    let headers = response.headers().clone();
    Ok(Response::empty()?.with_status(status).with_headers(headers))
}

fn cache_key(target: &str, lang: Option<&str>) -> String {
    let normalized_target = Url::parse(target)
        .map(|mut url| {
            url.set_fragment(None);
            url.to_string()
        })
        .unwrap_or_else(|_| target.to_string());
    let mut key = Url::parse("https://summaly-rs.cache/").expect("static cache URL must parse");
    {
        let mut query = key.query_pairs_mut();
        query.append_pair("v", "1");
        query.append_pair("url", &normalized_target);
        if let Some(lang) = lang {
            query.append_pair("lang", &lang.to_ascii_lowercase());
        }
    }
    key.to_string()
}

fn env_string(env: &Env, name: &str) -> Option<String> {
    env.var(name)
        .ok()
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
}

fn worker_config(env: &Env) -> Config {
    let mut config = Config::default();
    if let Some(value) = env_string(env, "SUMMALY_USER_AGENT") {
        config.user_agent = value;
    }
    if let Some(value) = env_string(env, "SUMMALY_FOLLOW_REDIRECTS")
        && let Ok(value) = parse_bool(&value)
    {
        config.follow_redirects = value;
    }
    if let Some(value) = env_string(env, "SUMMALY_RESPONSE_TIMEOUT")
        && let Ok(value) = value.parse()
    {
        config.response_timeout_ms = value;
    }
    if let Some(value) = env_string(env, "SUMMALY_OPERATION_TIMEOUT")
        && let Ok(value) = value.parse()
    {
        config.operation_timeout_ms = value;
    }
    if let Some(value) = env_string(env, "SUMMALY_CONTENT_LENGTH_LIMIT")
        && let Ok(value) = value.parse()
    {
        config.content_length_limit = value;
    }
    if let Some(value) = env_string(env, "SUMMALY_CONTENT_LENGTH_REQUIRED")
        && let Ok(value) = parse_bool(&value)
    {
        config.content_length_required = value;
    }
    if let Some(value) = env_string(env, "SUMMALY_TWITCH_PLAYER_PARENT") {
        config.twitch_player_parent = Some(value);
    }
    config
}
