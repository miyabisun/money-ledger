//! Discord Webhook notification for funding shortfalls and low free cash.
//! Sends only when there is at least one alert AND `DISCORD_WEBHOOK_URL` is configured.

use serde::{Deserialize, Serialize};

use crate::{analytics::RunwayReport, error::Error};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifyRequest {
    #[serde(default)]
    pub free_cash_threshold_yen: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NotifyAlert {
    pub key: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NotifyResponse {
    pub sent: bool,
    pub reason: &'static str,
    pub alerts: Vec<NotifyAlert>,
}

/// Evaluates runway state and collects any shortfall or free-cash threshold alerts.
#[must_use]
pub fn collect_alerts(
    runway: &RunwayReport,
    free_cash_threshold_yen: Option<i64>,
) -> Vec<NotifyAlert> {
    let mut alerts = Vec::new();
    for bank in &runway.bank_runways {
        for ev in &bank.events {
            if ev.shortfall_yen > 0 {
                alerts.push(NotifyAlert {
                    key: ev.shortfall_key.clone(),
                    message: format!(
                        "[引落不足] {} / {} ({}) 不足 {}円 (入金期限: {})",
                        bank.account_name,
                        ev.title,
                        ev.effective_date,
                        ev.shortfall_yen,
                        ev.funding_deadline_at,
                    ),
                });
            }
        }
    }
    if let Some(threshold) = free_cash_threshold_yen
        && runway.free_cash_yen < threshold
    {
        alerts.push(NotifyAlert {
            key: "money-ledger:free-cash-below-threshold".to_owned(),
            message: format!(
                "[自由資金警告] 実質自由資金 {}円 が閾値 {}円 を下回っています",
                runway.free_cash_yen, threshold
            ),
        });
    }
    alerts
}

/// Sends Discord webhook if alerts exist and webhook URL is configured.
///
/// # Errors
/// Returns an error if the HTTP request to Discord fails or returns a non-success status.
pub async fn send_notifications(
    runway: &RunwayReport,
    threshold_override: Option<i64>,
) -> Result<NotifyResponse, Error> {
    let threshold = threshold_override.or_else(|| {
        std::env::var("FREE_CASH_ALERT_THRESHOLD_YEN")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
    });
    let alerts = collect_alerts(runway, threshold);
    if alerts.is_empty() {
        return Ok(NotifyResponse {
            sent: false,
            reason: "no_alerts",
            alerts,
        });
    }
    let webhook = std::env::var("DISCORD_WEBHOOK_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let Some(webhook_url) = webhook else {
        return Ok(NotifyResponse {
            sent: false,
            reason: "webhook_not_configured",
            alerts,
        });
    };

    let content = alerts
        .iter()
        .map(|a| a.message.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| Error::Internal(format!("http client error: {e}")))?;
    let resp = client
        .post(&webhook_url)
        .json(&serde_json::json!({ "content": content }))
        .send()
        .await
        .map_err(|e| Error::Internal(format!("webhook request failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(Error::Internal(format!(
            "webhook returned status {}",
            resp.status()
        )));
    }
    Ok(NotifyResponse {
        sent: true,
        reason: "sent",
        alerts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::{BankRunway, RunwayEvent};

    #[test]
    fn no_alerts_when_balances_healthy() {
        let runway = RunwayReport {
            total_bank_cash_yen: 100_000,
            scheduled_bills_yen: 20_000,
            unbilled_card_spend_yen: 0,
            total_unpaid_debt_yen: 20_000,
            free_cash_yen: 80_000,
            last_reconciled_at: None,
            bank_runways: vec![],
            manual_bills: vec![],
        };
        assert!(
            collect_alerts(&runway, Some(50_000)).is_empty(),
            "healthy runway produces no alerts"
        );
    }

    #[test]
    fn collects_shortfall_and_free_cash_alerts() {
        let runway = RunwayReport {
            total_bank_cash_yen: 10_000,
            scheduled_bills_yen: 30_000,
            unbilled_card_spend_yen: 0,
            total_unpaid_debt_yen: 30_000,
            free_cash_yen: -20_000,
            last_reconciled_at: None,
            bank_runways: vec![BankRunway {
                account_id: 1,
                account_name: "Main Bank".to_owned(),
                institution: None,
                current_balance_yen: 10_000,
                funding_cutoff_days_before: 1,
                funding_cutoff_time: "23:59".to_owned(),
                retry_cutoff_time: None,
                has_shortfall: true,
                max_shortfall_yen: 20_000,
                events: vec![RunwayEvent {
                    bill_id: 1,
                    title: "Card A".to_owned(),
                    issuer: "Card A".to_owned(),
                    due_date: "2026-12-28".to_owned(),
                    effective_date: "2026-12-28".to_owned(),
                    amount_yen: 30_000,
                    balance_before_yen: 10_000,
                    balance_after_yen: -20_000,
                    shortfall_yen: 20_000,
                    funding_deadline_at: "2026-12-27T23:59".to_owned(),
                    retry_deadline_at: None,
                    shortfall_key: "money-ledger:shortfall:1:2026-12-28".to_owned(),
                    evidence_url: None,
                }],
            }],
            manual_bills: vec![],
        };
        let alerts = collect_alerts(&runway, Some(0));
        assert_eq!(alerts.len(), 2, "shortfall + free cash alerts");
        assert_eq!(
            alerts[0].key, "money-ledger:shortfall:1:2026-12-28",
            "shortfall key preserved"
        );
    }
}
