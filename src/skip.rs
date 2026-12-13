//! Opening and ending times from AniSkip, so they can be skipped.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::time::Duration;

const ANISKIP: &str = "https://api.aniskip.com/v1/skip-times";

#[derive(Debug, Clone, PartialEq)]
pub struct SkipTime {
    pub skip_type: String,
    pub start_time: f64,
    pub end_time: f64,
}

#[derive(Deserialize)]
struct Response {
    found: bool,
    #[serde(default)]
    results: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    skip_type: String,
    interval: Interval,
}

#[derive(Deserialize)]
struct Interval {
    start_time: f64,
    end_time: f64,
}

/// The ranges to skip in one episode of a show with this MyAnimeList id.
pub async fn fetch(mal_id: u64, episode: u32) -> Result<Vec<SkipTime>> {
    anyhow::ensure!(episode > 0, "AniSkip needs an episode number");
    let client = crate::net::client(Duration::from_secs(8));
    let response: Response = client
        .get(format!("{ANISKIP}/{mal_id}/{episode}"))
        .query(&[("types[]", "op"), ("types[]", "ed")])
        .send()
        .await
        .context("AniSkip did not answer")?
        .error_for_status()?
        .json()
        .await
        .context("AniSkip sent an unreadable answer")?;
    Ok(if response.found {
        clean(response.results)
    } else {
        Vec::new()
    })
}

fn clean(results: Vec<Item>) -> Vec<SkipTime> {
    let mut ranges: Vec<SkipTime> = results
        .into_iter()
        .filter(|item| matches!(item.skip_type.as_str(), "op" | "ed" | "recap"))
        .filter(|item| {
            let Interval {
                start_time,
                end_time,
            } = item.interval;
            start_time.is_finite()
                && end_time.is_finite()
                && start_time >= 0.0
                && end_time > start_time
                && end_time <= 6.0 * 3600.0
        })
        .map(|item| SkipTime {
            skip_type: item.skip_type,
            start_time: item.interval.start_time,
            end_time: item.interval.end_time,
        })
        .collect();
    ranges.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_sane_opening_and_ending_ranges() {
        let item = |kind: &str, start_time: f64, end_time: f64| Item {
            skip_type: kind.into(),
            interval: Interval {
                start_time,
                end_time,
            },
        };
        let ranges = clean(vec![
            item("ed", 1300.0, 1390.0),
            item("op", 90.0, 150.0),
            item("preview", 1400.0, 1450.0),
            item("op", 1500.0, 1490.0),
        ]);
        assert_eq!(
            ranges
                .iter()
                .map(|r| r.skip_type.as_str())
                .collect::<Vec<_>>(),
            ["op", "ed"]
        );
    }
}
