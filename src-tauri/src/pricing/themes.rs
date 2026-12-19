use crate::game::adapter_for;
use crate::models::{AppConfig, CurrencyStyle, DecayRule, GameId, StalenessTier};

pub fn default_currency_styles() -> Vec<CurrencyStyle> {
    [
        ("divine", "Div", "#FFDD57"),
        ("exalted", "Ex", "#FF9955"),
        ("chaos", "C", "#B2F66D"),
        ("mirror", "Mir", "#68EEFF"),
        ("annul", "Ann", "#F099FF"),
        ("regal", "Reg", "#80B9FF"),
        ("alch", "Alch", "#FFE7AD"),
        ("alchemy", "Alch", "#FFE7AD"),
        ("vaal", "Vaal", "#FF7878"),
        ("gcp", "GCP", "#7CF6C1"),
        ("chance", "Ch", "#E3EDFF"),
        ("fusing", "Fus", "#CBB0FF"),
        ("jewellers", "Jew", "#FFB6D3"),
    ]
    .into_iter()
    .map(|(currency, label, color)| CurrencyStyle {
        currency: currency.into(),
        label: label.into(),
        color: color.into(),
    })
    .collect()
}

pub fn default_decay_rules() -> Vec<DecayRule> {
    use StalenessTier::{Aging, Stale, VeryStale};
    [(24, 10.0, Aging), (48, 20.0, Stale), (72, 30.0, VeryStale)]
        .into_iter()
        .map(|(after_hours, discount_percent, tier)| DecayRule {
            after_hours,
            discount_percent,
            tier,
        })
        .collect()
}

pub fn default_config(game: GameId) -> AppConfig {
    AppConfig {
        game,
        league: "Standard".into(),
        account_name: String::new(),
        client_txt_path: None,
        sync_interval_secs: 300,
        overlay_enabled: false,
        calibration: adapter_for(game).default_calibration(),
        currency_styles: default_currency_styles(),
        decay_rules: default_decay_rules(),
    }
}
