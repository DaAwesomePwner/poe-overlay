use crate::models::{DecayRule, PricePoint, PriceSuggestion, ShopItem, StalenessTier};
use chrono::{DateTime, Utc};

// Rules need not be sorted. At equal thresholds prefer the larger valid discount.
fn applicable_rule(hours: i64, rules: &[DecayRule]) -> Option<&DecayRule> {
    rules
        .iter()
        .filter(|rule| {
            hours >= i64::from(rule.after_hours)
                && rule.tier != StalenessTier::Fresh
                && rule.discount_percent > 0.0
                && rule.discount_percent < 100.0
        })
        .max_by(|a, b| {
            a.after_hours
                .cmp(&b.after_hours)
                .then_with(|| a.discount_percent.total_cmp(&b.discount_percent))
        })
}

fn unchanged_hours(last_change: DateTime<Utc>, now: DateTime<Utc>) -> i64 {
    if now < last_change {
        -1
    } else {
        (now - last_change).num_hours()
    }
}

/// Classify the unchanged ask even when no lower price can be represented.
pub fn classify_staleness(
    last_price_change_at: DateTime<Utc>,
    rules: &[DecayRule],
    now: DateTime<Utc>,
) -> StalenessTier {
    applicable_rule(unchanged_hours(last_price_change_at, now), rules)
        .map_or(StalenessTier::Fresh, |rule| rule.tier)
}

pub fn suggest_price(
    price: &PricePoint,
    last_price_change_at: DateTime<Utc>,
    rules: &[DecayRule],
    now: DateTime<Utc>,
) -> Option<PriceSuggestion> {
    let hours = unchanged_hours(last_price_change_at, now);
    let rule = applicable_rule(hours, rules)?;
    if !price.amount.is_finite() || price.amount <= 0.0 || price.currency.trim().is_empty() {
        return None;
    }
    let target = price.amount * (1.0 - rule.discount_percent / 100.0);
    let ticks = match price.currency.as_str() {
        "divine" | "mirror" if target < 10.0 => 10.0,
        "divine" | "mirror" => 2.0,
        _ => 1.0,
    };
    let amount = (target * ticks).round() / ticks;
    // Avoid a disproportionate discount when the next tick is too far away.
    if amount <= 0.0 || amount >= price.amount {
        return None;
    }
    Some(PriceSuggestion {
        amount,
        currency: price.currency.clone(),
        tier: rule.tier,
        reason: format!(
            "Price unchanged for {hours}h. Target discount of {}% rounded to {amount} {}.",
            rule.discount_percent, price.currency
        ),
    })
}

pub fn apply_pricing(item: &mut ShopItem, rules: &[DecayRule], now: DateTime<Utc>) {
    item.suggestion = suggest_price(&item.price, item.last_price_change_at, rules, now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pricing::default_decay_rules;
    use StalenessTier::*;
    use chrono::Duration;

    #[test]
    fn thresholds_are_inclusive_and_order_independent() {
        let start = DateTime::UNIX_EPOCH;
        let mut rules = default_decay_rules();
        rules.reverse();
        for (hours, tier) in [(23, Fresh), (24, Aging), (48, Stale), (72, VeryStale)] {
            assert_eq!(
                classify_staleness(start, &rules, start + Duration::hours(hours)),
                tier
            );
        }
        assert_eq!(classify_staleness(start, &[], start), Fresh);
    }

    #[test]
    fn ignore_invalid_rules_and_future_prices() {
        let now = DateTime::UNIX_EPOCH;
        let mut rules = vec![];
        for discount_percent in [-1.0, 0.0, 100.0, 110.0, f64::NAN] {
            rules.push(DecayRule {
                after_hours: 0,
                discount_percent,
                tier: Stale,
            });
        }
        rules.push(DecayRule {
            after_hours: 0,
            discount_percent: 50.0,
            tier: Fresh,
        });
        assert_eq!(classify_staleness(now, &rules, now), Fresh);
        rules.extend([
            DecayRule {
                after_hours: 0,
                discount_percent: 20.0,
                tier: Stale,
            },
            DecayRule {
                after_hours: 0,
                discount_percent: 10.0,
                tier: Aging,
            },
        ]);
        assert_eq!(classify_staleness(now, &rules, now), Stale);
        assert_eq!(
            classify_staleness(now + Duration::seconds(1), &rules, now),
            Fresh
        );
    }

    #[test]
    fn rounds_in_currency_ticks_or_abstains() {
        let now = DateTime::UNIX_EPOCH;
        let suggest = |currency: &str, amount| {
            let price = PricePoint {
                amount,
                currency: currency.into(),
                observed_at: now,
            };
            suggest_price(
                &price,
                now - Duration::hours(24),
                &default_decay_rules(),
                now,
            )
            .map(|p| p.amount)
        };
        assert_eq!(suggest("divine", 1.8), Some(1.6));
        assert_eq!(suggest("mirror", 13.0), Some(11.5));
        assert_eq!(suggest("chaos", 12.0), Some(11.0));
        assert_eq!(suggest("exalted", 19.0), Some(17.0));
        assert_eq!(suggest("divine", 0.1), None);
        for amount in [-2.0, 0.0, 0.1, 1.0, f64::INFINITY, f64::NAN] {
            assert_eq!(suggest("chaos", amount), None);
        }
    }
}
