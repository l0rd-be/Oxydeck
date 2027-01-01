//! Settings shared by all accounts: refresh rate, update checks, full-disk thresholds.
//! Read once per request, like units: a page and its figures always follow the same values.
use std::time::Duration;

use anyhow::{Result, bail};

use crate::{i18n::msg, store::Store};

const REFRESH: &str = "refresh";
const UPDATES: &str = "updates";
const DISK: &str = "disk";
const REANNOUNCE: &str = "reannounce";

/// Offered rates, in seconds.
pub const REFRESH_CHOICES: [u64; 4] = [2, 5, 10, 30];

/// Free share of the disk, in percent, below which to warn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    pub warning: u8,
    pub critical: u8,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds { warning: 15, critical: 5 }
    }
}

impl Thresholds {
    pub fn parse(warning: &str, critical: &str) -> Result<Self> {
        let percent = |v: &str| v.trim().parse().ok().filter(|n| (1..=99).contains(n));
        let (Some(warning), Some(critical)) = (percent(warning), percent(critical)) else {
            bail!(msg!("Enter thresholds as whole numbers, from 1 to 99"));
        };
        if critical >= warning {
            bail!(msg!("The critical threshold must be lower than the warning threshold"));
        }
        Ok(Thresholds { warning, critical })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Period of polling, open pages and charts.
    pub refresh: Duration,
    /// When off, no request goes to GitHub and no version is reported.
    pub updates: bool,
    pub disk: Thresholds,
    /// Oxydeck contacts the trackers of stuck torrents by itself. Off unless asked for: trackers have rules on it.
    pub reannounce: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { refresh: Duration::from_secs(5), updates: true, disk: Thresholds::default(), reannounce: false }
    }
}

tokio::task_local! {
    static CURRENT: Options;
}

pub async fn scope<F: Future>(options: Options, f: F) -> F::Output {
    CURRENT.scope(options, f).await
}

/// Settings of the current request.
pub fn current() -> Options {
    CURRENT.try_with(|o| *o).unwrap_or_default()
}

/// Saved settings; `poll` (`OXYDECK_POLL_SECS`) applies until a rate is chosen.
pub fn saved(store: &Store, poll: Duration) -> Options {
    let setting = |key| store.setting(key).ok().flatten();
    let refresh = setting(REFRESH).and_then(|v| v.parse().ok()).filter(|s| *s > 0);
    let disk = setting(DISK).and_then(|v| v.split_once(' ').and_then(|(w, c)| Thresholds::parse(w, c).ok()));
    Options {
        refresh: refresh.map_or(poll, Duration::from_secs),
        updates: updates(store),
        disk: disk.unwrap_or_default(),
        reannounce: setting(REANNOUNCE).as_deref() == Some("on"),
    }
}

pub fn updates(store: &Store) -> bool {
    store.setting(UPDATES).ok().flatten().as_deref() != Some("off")
}

/// Rates to offer: the one from `OXYDECK_POLL_SECS` is added if it differs.
pub fn refresh_choices(poll: Duration) -> Vec<u64> {
    let mut choices = REFRESH_CHOICES.to_vec();
    if !choices.contains(&poll.as_secs()) {
        choices.push(poll.as_secs());
        choices.sort_unstable();
    }
    choices
}

pub fn save_refresh(store: &Store, secs: u64) -> Result<()> {
    store.set_setting(REFRESH, &secs.to_string())
}

pub fn save_updates(store: &Store, on: bool) -> Result<()> {
    store.set_setting(UPDATES, if on { "on" } else { "off" })
}

pub fn save_reannounce(store: &Store, on: bool) -> Result<()> {
    store.set_setting(REANNOUNCE, if on { "on" } else { "off" })
}

pub fn save_disk(store: &Store, t: Thresholds) -> Result<()> {
    store.set_setting(DISK, &format!("{} {}", t.warning, t.critical))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_stay_in_order_and_in_range() {
        for (warning, critical, ok) in [
            ("15", "5", true),
            ("99", "1", true),
            (" 2 ", "1", true),
            ("5", "5", false),
            ("5", "15", false),
            ("15", "0", false),
            ("100", "5", false),
            ("-1", "5", false),
            ("15,5", "5", false),
            ("", "5", false),
            ("15", "", false),
            ("300", "5", false),
            ("NaN", "5", false),
        ] {
            assert_eq!(Thresholds::parse(warning, critical).is_ok(), ok, "{warning} / {critical}");
        }
    }

    #[test]
    fn the_environment_decides_until_a_choice_is_saved() {
        let store = Store::in_memory(&[7; 32]).unwrap();
        let poll = Duration::from_secs(7);
        assert_eq!(saved(&store, poll), Options { refresh: poll, ..Options::default() });
        assert_eq!(refresh_choices(poll), [2, 5, 7, 10, 30]);
        assert_eq!(refresh_choices(Duration::from_secs(10)), REFRESH_CHOICES);

        save_refresh(&store, 30).unwrap();
        save_updates(&store, false).unwrap();
        save_disk(&store, Thresholds { warning: 20, critical: 10 }).unwrap();
        save_reannounce(&store, true).unwrap();
        let want = Options {
            refresh: Duration::from_secs(30),
            updates: false,
            disk: Thresholds { warning: 20, critical: 10 },
            reannounce: true,
        };
        assert_eq!(saved(&store, poll), want);

        // Unreadable values: back to the originals.
        for (key, value) in [(REFRESH, "0"), (DISK, "5 15"), (UPDATES, "?"), (REANNOUNCE, "?")] {
            store.set_setting(key, value).unwrap();
        }
        assert_eq!(saved(&store, poll), Options { refresh: poll, ..Options::default() });
    }
}
