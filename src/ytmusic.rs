use std::collections::HashSet;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use ureq::Resolver;

use crate::models::{DiscoveredRelease, IpMode, ProfileKind};

const YTMUSIC_BROWSE_URL: &str = "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false";
const CLIENT_VERSION: &str = "1.20261201.01.00";
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

struct IpFilteredResolver {
    ip_mode: IpMode,
}

impl Resolver for IpFilteredResolver {
    fn resolve(&self, netloc: &str) -> io::Result<Vec<SocketAddr>> {
        let all: Vec<SocketAddr> = netloc.to_socket_addrs()?.collect();
        let filtered: Vec<SocketAddr> = match self.ip_mode {
            IpMode::Ipv4 => all.iter().copied().filter(SocketAddr::is_ipv4).collect(),
            IpMode::Ipv6 => all.iter().copied().filter(SocketAddr::is_ipv6).collect(),
            IpMode::Auto => all.clone(),
        };
        if filtered.is_empty() {
            Ok(all)
        } else {
            Ok(filtered)
        }
    }
}

#[derive(Debug, Clone)]
pub struct ArtistDiscography {
    pub artist_name: String,
    pub releases: Vec<DiscoveredRelease>,
}

#[derive(Debug, Clone)]
struct ShelfMoreEndpoint {
    browse_id: String,
    params: Option<String>,
}

#[derive(Debug, Clone)]
struct ParsedShelf {
    title: String,
    more: Option<ShelfMoreEndpoint>,
    items: Vec<RawReleaseItem>,
}

#[derive(Debug, Clone)]
struct RawReleaseItem {
    title: String,
    subtitle: String,
    playlist_id: Option<String>,
    browse_id: Option<String>,
}

fn build_agent(ip_mode: IpMode) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .resolver(IpFilteredResolver { ip_mode })
        .build()
}

fn post_browse(agent: &ureq::Agent, payload: Value) -> Result<Value> {
    let body = json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": CLIENT_VERSION,
                "hl": "en",
                "gl": "US"
            }
        }
    });

    let mut merged = body;
    if let (Some(dst), Some(src)) = (merged.as_object_mut(), payload.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }

    let response = agent
        .post(YTMUSIC_BROWSE_URL)
        .set("Content-Type", "application/json")
        .set("User-Agent", USER_AGENT)
        .set("Origin", "https://music.youtube.com")
        .send_json(merged)
        .context("Failed to query YouTube Music API")?;

    let val: Value = response
        .into_json()
        .context("Failed to decode YouTube Music JSON response")?;
    Ok(val)
}

/// Fetches pure YouTube Music audio releases (Albums, EPs, Singles) for an artist channel ID.
/// Albums and EPs are classified as `ProfileKind::Album`; Singles as `ProfileKind::Single`.
pub fn fetch_artist_discography(
    channel_id: &str,
    fallback_artist_name: &str,
    ip_mode: IpMode,
) -> Result<ArtistDiscography> {
    let agent = build_agent(ip_mode);
    let root = post_browse(&agent, json!({ "browseId": channel_id }))?;

    let artist_name = extract_artist_name(&root)
        .unwrap_or_else(|| fallback_artist_name.to_string());

    let mut shelves = Vec::new();
    collect_carousel_shelves(&root, &mut shelves);

    let mut releases = Vec::new();
    let mut seen_ids = HashSet::new();

    for shelf in shelves {
        let lower = shelf.title.trim().to_ascii_lowercase();
        let is_albums_shelf = lower == "albums";
        let is_singles_shelf = lower.starts_with("singles");
        if !is_albums_shelf && !is_singles_shelf {
            continue;
        }

        let items = if let Some(more) = shelf.more {
            fetch_all_grid_items(&agent, &more.browse_id, more.params.as_deref())
                .unwrap_or(shelf.items)
        } else {
            shelf.items
        };

        for item in items {
            let Some(pid) = resolve_playlist_id(&agent, &item) else {
                continue;
            };
            if !seen_ids.insert(pid.clone()) {
                continue;
            }
            let kind = classify_ytmusic_release(is_albums_shelf, &item.subtitle);
            releases.push(DiscoveredRelease {
                release_id: pid.clone(),
                release_url: format!("https://music.youtube.com/playlist?list={pid}"),
                title: item.title,
                release_profile: Some(kind),
            });
        }
    }

    if releases.is_empty() {
        bail!("No YouTube Music albums or singles found for channel '{channel_id}'");
    }

    Ok(ArtistDiscography {
        artist_name,
        releases,
    })
}

/// Classifies a YouTube Music release as Album (Albums and EPs) or Single.
pub fn classify_ytmusic_release(is_albums_shelf: bool, subtitle: &str) -> ProfileKind {
    if is_albums_shelf {
        return ProfileKind::Album;
    }
    let first_part = subtitle
        .split('•')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if first_part == "ep" || first_part == "album" {
        ProfileKind::Album
    } else {
        ProfileKind::Single
    }
}

fn resolve_playlist_id(agent: &ureq::Agent, item: &RawReleaseItem) -> Option<String> {
    if let Some(ref pid) = item.playlist_id
        && !pid.trim().is_empty()
    {
        return Some(pid.clone());
    }
    let browse_id = item.browse_id.as_deref()?;
    let page = post_browse(agent, json!({ "browseId": browse_id })).ok()?;
    find_first_audio_playlist_id(&page)
}

fn fetch_all_grid_items(
    agent: &ureq::Agent,
    browse_id: &str,
    params: Option<&str>,
) -> Result<Vec<RawReleaseItem>> {
    let mut payload = json!({ "browseId": browse_id });
    if let Some(p) = params {
        payload["params"] = json!(p);
    }

    let mut page = post_browse(agent, payload)?;
    let mut all_items = Vec::new();
    let mut seen_tokens = HashSet::new();

    for _ in 0..20 {
        collect_two_row_items(&page, &mut all_items);
        let Some(token) = find_continuation_token(&page) else {
            break;
        };
        if !seen_tokens.insert(token.clone()) {
            break;
        }
        page = post_browse(agent, json!({ "continuation": token }))?;
    }

    Ok(all_items)
}

fn extract_artist_name(root: &Value) -> Option<String> {
    let header = root
        .get("header")?
        .get("musicImmersiveHeaderRenderer")
        .or_else(|| root.get("header")?.get("musicVisualHeaderRenderer"))?;
    let text = collect_runs_text(header.get("title")?);
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn collect_carousel_shelves(val: &Value, out: &mut Vec<ParsedShelf>) {
    match val {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicCarouselShelfRenderer")
                && let Some(parsed) = parse_carousel_shelf(shelf)
            {
                out.push(parsed);
            }
            for v in map.values() {
                collect_carousel_shelves(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_carousel_shelves(v, out);
            }
        }
        _ => {}
    }
}

fn parse_carousel_shelf(shelf: &Value) -> Option<ParsedShelf> {
    let header = shelf
        .get("header")?
        .get("musicCarouselShelfBasicHeaderRenderer")?;
    let title = collect_runs_text(header.get("title")?);
    let more_ep = header
        .get("moreContentButton")
        .and_then(|b| b.get("buttonRenderer"))
        .and_then(|b| b.get("navigationEndpoint"))
        .and_then(|n| n.get("browseEndpoint"))
        .and_then(|ep| {
            let browse_id = ep.get("browseId")?.as_str()?.to_string();
            let params = ep
                .get("params")
                .and_then(|p| p.as_str())
                .map(ToString::to_string);
            Some(ShelfMoreEndpoint { browse_id, params })
        });

    let mut items = Vec::new();
    if let Some(contents) = shelf.get("contents") {
        collect_two_row_items(contents, &mut items);
    }

    Some(ParsedShelf {
        title,
        more: more_ep,
        items,
    })
}

fn collect_two_row_items(val: &Value, out: &mut Vec<RawReleaseItem>) {
    match val {
        Value::Object(map) => {
            if let Some(r2) = map.get("musicTwoRowItemRenderer")
                && let Some(item) = parse_two_row_item(r2)
            {
                out.push(item);
            }
            for v in map.values() {
                collect_two_row_items(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_two_row_items(v, out);
            }
        }
        _ => {}
    }
}

fn parse_two_row_item(r2: &Value) -> Option<RawReleaseItem> {
    let title = collect_runs_text(r2.get("title")?);
    if title.is_empty() {
        return None;
    }
    let subtitle = r2
        .get("subtitle")
        .map(collect_runs_text)
        .unwrap_or_default();

    let browse_id = r2
        .get("navigationEndpoint")
        .and_then(|n| n.get("browseEndpoint"))
        .and_then(|b| b.get("browseId"))
        .and_then(|s| s.as_str())
        .map(ToString::to_string);

    let playlist_id = r2
        .get("thumbnailOverlay")
        .and_then(|o| o.get("musicItemThumbnailOverlayRenderer"))
        .and_then(|c| c.get("content"))
        .and_then(|b| b.get("musicPlayButtonRenderer"))
        .and_then(|p| p.get("playNavigationEndpoint"))
        .and_then(|n| n.get("watchPlaylistEndpoint"))
        .and_then(|w| w.get("playlistId"))
        .and_then(|s| s.as_str())
        .map(ToString::to_string);

    Some(RawReleaseItem {
        title,
        subtitle,
        playlist_id,
        browse_id,
    })
}

fn find_first_audio_playlist_id(val: &Value) -> Option<String> {
    match val {
        Value::Object(map) => {
            if let Some(pid) = map.get("playlistId").and_then(|v| v.as_str())
                && pid.starts_with("OLAK5uy_")
            {
                return Some(pid.to_string());
            }
            for v in map.values() {
                if let Some(found) = find_first_audio_playlist_id(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_first_audio_playlist_id(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_continuation_token(val: &Value) -> Option<String> {
    match val {
        Value::Object(map) => {
            if let Some(next) = map.get("nextContinuationData")
                && let Some(tok) = next.get("continuation").and_then(|v| v.as_str())
            {
                return Some(tok.to_string());
            }
            for v in map.values() {
                if let Some(found) = find_continuation_token(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_continuation_token(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn collect_runs_text(val: &Value) -> String {
    let mut out = String::new();
    if let Some(runs) = val.get("runs").and_then(|r| r.as_array()) {
        for run in runs {
            if let Some(text) = run.get("text").and_then(|t| t.as_str()) {
                out.push_str(text);
            }
        }
    }
    out.trim().to_string()
}

/// Extracts a `UC...` channel ID directly from a YouTube/YT Music channel URL if present.
pub fn extract_channel_id_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let segments: Vec<&str> = parsed.path_segments()?.collect();
    for pair in segments.windows(2) {
        if pair[0] == "channel" && pair[1].starts_with("UC") {
            return Some(pair[1].to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_albums_eps_and_singles() {
        assert_eq!(classify_ytmusic_release(true, "2026"), ProfileKind::Album);
        assert_eq!(
            classify_ytmusic_release(false, "EP • 2023"),
            ProfileKind::Album
        );
        assert_eq!(
            classify_ytmusic_release(false, "Single • 2026"),
            ProfileKind::Single
        );
    }

    #[test]
    fn parses_ytmusic_artist_shelves_fixture() {
        let fixture = json!({
            "header": {
                "musicImmersiveHeaderRenderer": {
                    "title": { "runs": [{ "text": "Kanro" }] }
                }
            },
            "contents": [
                {
                    "musicCarouselShelfRenderer": {
                        "header": {
                            "musicCarouselShelfBasicHeaderRenderer": {
                                "title": { "runs": [{ "text": "Albums" }] }
                            }
                        },
                        "contents": [
                            {
                                "musicTwoRowItemRenderer": {
                                    "title": { "runs": [{ "text": "Angels" }] },
                                    "subtitle": { "runs": [{ "text": "2026" }] },
                                    "thumbnailOverlay": {
                                        "musicItemThumbnailOverlayRenderer": {
                                            "content": {
                                                "musicPlayButtonRenderer": {
                                                    "playNavigationEndpoint": {
                                                        "watchPlaylistEndpoint": {
                                                            "playlistId": "OLAK5uy_l5YSfmJoEIgCbt9tcw7dLh88Rs__eOzVI"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        ]
                    }
                },
                {
                    "musicCarouselShelfRenderer": {
                        "header": {
                            "musicCarouselShelfBasicHeaderRenderer": {
                                "title": { "runs": [{ "text": "Singles & EPs" }] }
                            }
                        },
                        "contents": [
                            {
                                "musicTwoRowItemRenderer": {
                                    "title": { "runs": [{ "text": "Crystals" }] },
                                    "subtitle": { "runs": [{ "text": "EP • 2023" }] },
                                    "thumbnailOverlay": {
                                        "musicItemThumbnailOverlayRenderer": {
                                            "content": {
                                                "musicPlayButtonRenderer": {
                                                    "playNavigationEndpoint": {
                                                        "watchPlaylistEndpoint": {
                                                            "playlistId": "OLAK5uy_ep_crystals"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            },
                            {
                                "musicTwoRowItemRenderer": {
                                    "title": { "runs": [{ "text": "Lighthouse" }] },
                                    "subtitle": { "runs": [{ "text": "Single • 2026" }] },
                                    "thumbnailOverlay": {
                                        "musicItemThumbnailOverlayRenderer": {
                                            "content": {
                                                "musicPlayButtonRenderer": {
                                                    "playNavigationEndpoint": {
                                                        "watchPlaylistEndpoint": {
                                                            "playlistId": "OLAK5uy_lg6iGYHCWIUyBJmel2clPAV7Zzeg2N9O4"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        ]
                    }
                }
            ]
        });

        assert_eq!(extract_artist_name(&fixture).as_deref(), Some("Kanro"));
        let mut shelves = Vec::new();
        collect_carousel_shelves(&fixture, &mut shelves);
        assert_eq!(shelves.len(), 2);
        assert_eq!(shelves[0].title, "Albums");
        assert_eq!(shelves[0].items[0].title, "Angels");
        assert_eq!(
            shelves[0].items[0].playlist_id.as_deref(),
            Some("OLAK5uy_l5YSfmJoEIgCbt9tcw7dLh88Rs__eOzVI")
        );
        assert_eq!(
            classify_ytmusic_release(false, &shelves[1].items[0].subtitle),
            ProfileKind::Album
        );
        assert_eq!(
            classify_ytmusic_release(false, &shelves[1].items[1].subtitle),
            ProfileKind::Single
        );
    }

    #[test]
    fn extracts_channel_id_from_channel_url() {
        assert_eq!(
            extract_channel_id_from_url("https://music.youtube.com/channel/UCUxZmaylwaJH4ioBRM_HMRQ"),
            Some("UCUxZmaylwaJH4ioBRM_HMRQ".to_string())
        );
        assert_eq!(
            extract_channel_id_from_url("https://music.youtube.com/@kanromusic"),
            None
        );
    }
}
