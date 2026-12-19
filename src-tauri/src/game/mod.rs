//! Game-specific trade, layout and passive client discovery conventions.

use crate::models::{GameId, GridCalibration, NormalizedRect};
use reqwest::Url;
use std::{env, path::PathBuf};

pub struct Poe2Adapter;
pub struct Poe1Adapter;

pub fn adapter_for(game: GameId) -> &'static dyn GameAdapter {
    match game {
        GameId::Poe2 => &Poe2Adapter,
        GameId::Poe1 => &Poe1Adapter,
    }
}

pub trait GameAdapter: Send + Sync {
    fn game_id(&self) -> GameId;
    fn search_url(&self, league: &str) -> Url;
    fn fetch_url(&self, ids: &[&str]) -> Url;

    fn trade_status(&self) -> &'static str {
        "securable"
    }

    /// Supported (columns, rows), default first.
    fn grid_sizes(&self) -> &'static [(u8, u8)];

    /// Approximate starting regions for calibration on a 16:9 client.
    fn default_calibration(&self) -> GridCalibration {
        let (columns, rows) = self.grid_sizes()[0];
        GridCalibration {
            grid: NormalizedRect {
                x: 0.02,
                y: 0.18,
                width: 0.36,
                height: 0.64,
            },
            title: NormalizedRect {
                x: 0.10,
                y: 0.055,
                width: 0.20,
                height: 0.055,
            },
            columns,
            rows,
            confirmed: false,
        }
    }

    /// Match the title as well as the executable: both clients share binary names.
    fn window_title(&self) -> &'static str;

    fn process_names(&self) -> &'static [&'static str] {
        &[
            "PathOfExile.exe",
            "PathOfExileSteam.exe",
            "PathOfExile_x64.exe",
            "PathOfExile_x64Steam.exe",
            "PathOfExileEGS.exe",
        ]
    }

    fn client_txt_candidates(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for (key, fallback) in [
            ("ProgramFiles(x86)", r"C:\Program Files (x86)"),
            ("ProgramFiles", r"C:\Program Files"),
        ] {
            let root = env::var_os(key)
                .map(PathBuf::from)
                .unwrap_or_else(|| fallback.into());
            for vendor in ["Grinding Gear Games", r"Steam\steamapps\common"] {
                paths.push(
                    root.join(vendor)
                        .join(self.window_title())
                        .join("logs")
                        .join("Client.txt"),
                );
            }
        }
        paths
    }
}

// Append a single URL segment so league names cannot change the query or path structure.
fn endpoint(base: &str, segment: &str) -> Url {
    let mut url = Url::parse(base).expect("valid trade endpoint");
    url.path_segments_mut()
        .expect("HTTPS endpoint")
        .push(segment);
    url
}

impl GameAdapter for Poe2Adapter {
    fn game_id(&self) -> GameId {
        GameId::Poe2
    }

    fn search_url(&self, league: &str) -> Url {
        endpoint("https://www.pathofexile.com/api/trade2/search/poe2", league)
    }

    fn fetch_url(&self, ids: &[&str]) -> Url {
        endpoint(
            "https://www.pathofexile.com/api/trade2/fetch",
            &ids.join(","),
        )
    }

    fn grid_sizes(&self) -> &'static [(u8, u8)] {
        &[(12, 12)]
    }

    fn window_title(&self) -> &'static str {
        "Path of Exile 2"
    }
}

impl GameAdapter for Poe1Adapter {
    fn game_id(&self) -> GameId {
        GameId::Poe1
    }

    fn search_url(&self, league: &str) -> Url {
        endpoint("https://www.pathofexile.com/api/trade/search", league)
    }

    fn fetch_url(&self, ids: &[&str]) -> Url {
        endpoint(
            "https://www.pathofexile.com/api/trade/fetch",
            &ids.join(","),
        )
    }

    fn grid_sizes(&self) -> &'static [(u8, u8)] {
        &[(12, 12), (24, 24)]
    }

    fn window_title(&self) -> &'static str {
        "Path of Exile"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poe2_endpoints_encode_league_and_batch_ids() {
        let adapter = adapter_for(GameId::Poe2);
        assert_eq!(
            adapter.search_url("Hardcore A/B?#").as_str(),
            "https://www.pathofexile.com/api/trade2/search/poe2/Hardcore%20A%2FB%3F%23"
        );
        assert_eq!(
            adapter.fetch_url(&["abc", "xyz"]).as_str(),
            "https://www.pathofexile.com/api/trade2/fetch/abc,xyz"
        );
        assert_eq!(adapter.grid_sizes(), &[(12, 12)]);
    }

    #[test]
    fn poe1_endpoints_and_quad_grid() {
        let adapter = adapter_for(GameId::Poe1);
        assert_eq!(
            adapter.search_url("Standard").as_str(),
            "https://www.pathofexile.com/api/trade/search/Standard"
        );
        assert_eq!(
            adapter.fetch_url(&["abc"]).as_str(),
            "https://www.pathofexile.com/api/trade/fetch/abc"
        );
        assert_eq!(adapter.grid_sizes(), &[(12, 12), (24, 24)]);
    }

    #[test]
    fn dispatch_selects_client_and_instant_buyout() {
        for (game, title) in [
            (GameId::Poe2, "Path of Exile 2"),
            (GameId::Poe1, "Path of Exile"),
        ] {
            let adapter = adapter_for(game);
            assert_eq!(adapter.game_id(), game);
            assert_eq!(adapter.trade_status(), "securable");
            assert_eq!(adapter.window_title(), title);
            assert!(adapter.process_names().contains(&"PathOfExileSteam.exe"));
            let suffix = PathBuf::from(title).join("logs").join("Client.txt");
            assert!(
                adapter
                    .client_txt_candidates()
                    .iter()
                    .any(|p| p.ends_with(&suffix))
            );
            let calibration = adapter.default_calibration();
            assert_eq!((calibration.columns, calibration.rows), (12, 12));
            assert!(!calibration.confirmed);
        }
    }
}
