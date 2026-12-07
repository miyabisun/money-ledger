//! Pure financial analytics: account balance computation, cashflow runway,
//! double-count-free unpaid debt, monthly PL (excluding transfers), and BS net worth.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use crate::{
    calendar::{Date, funding_deadline, previous_closing_date},
    domain::{
        Account, AccountKind, Bill, BillStatus, BillingRule, Holding, MarketPrice, PaymentMethod,
        Transaction, TransactionKind, TransactionStatus, evaluate_holding_yen,
    },
};

/// Computes the current balance of an account from its anchor balance plus all
/// transactions occurring strictly after the anchor date (or all transactions if unanchored).
#[must_use]
pub fn compute_account_balance(account: &Account, transactions: &[Transaction]) -> i64 {
    let anchor_date = account
        .anchored_at
        .as_deref()
        .and_then(|s| Date::parse_prefix(s).ok());
    let mut balance = account.anchored_balance_yen;
    for tx in transactions {
        if tx.status == TransactionStatus::NeedsReview {
            continue;
        }
        let Ok(tx_date) = Date::parse(&tx.occurred_on) else {
            continue;
        };
        if let Some(anchor) = anchor_date
            && tx_date <= anchor
        {
            continue;
        }
        if tx.account_id == account.id {
            match tx.kind {
                TransactionKind::Income => balance += tx.amount_yen,
                TransactionKind::Expense | TransactionKind::Transfer => balance -= tx.amount_yen,
            }
        }
        if tx.kind == TransactionKind::Transfer && tx.transfer_peer_account_id == Some(account.id) {
            balance += tx.amount_yen;
        }
    }
    balance
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RunwayEvent {
    pub bill_id: i64,
    pub title: String,
    pub issuer: String,
    pub due_date: String,
    pub effective_date: String,
    pub amount_yen: i64,
    pub balance_before_yen: i64,
    pub balance_after_yen: i64,
    pub shortfall_yen: i64,
    pub funding_deadline_at: String,
    pub retry_deadline_at: Option<String>,
    pub shortfall_key: String,
    pub evidence_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BankRunway {
    pub account_id: i64,
    pub account_name: String,
    pub institution: Option<String>,
    pub current_balance_yen: i64,
    pub funding_cutoff_days_before: i32,
    pub funding_cutoff_time: String,
    pub retry_cutoff_time: Option<String>,
    pub has_shortfall: bool,
    pub max_shortfall_yen: i64,
    pub events: Vec<RunwayEvent>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ManualBillEvent {
    pub bill_id: i64,
    pub title: String,
    pub issuer: String,
    pub due_date: String,
    pub effective_date: String,
    pub amount_yen: i64,
    pub evidence_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RunwayReport {
    pub total_bank_cash_yen: i64,
    pub scheduled_bills_yen: i64,
    pub unbilled_card_spend_yen: i64,
    pub total_unpaid_debt_yen: i64,
    pub free_cash_yen: i64,
    pub last_reconciled_at: Option<String>,
    pub bank_runways: Vec<BankRunway>,
    pub manual_bills: Vec<ManualBillEvent>,
}

/// Computes unbilled credit card spend strictly after each card's latest billed closing date.
fn compute_unbilled_card_spend(
    accounts: &[Account],
    billing_rules: &[BillingRule],
    bills: &[Bill],
    transactions: &[Transaction],
) -> i64 {
    let rules_by_id: HashMap<i64, &BillingRule> = billing_rules.iter().map(|r| (r.id, r)).collect();

    let mut billed_through_by_card: HashMap<i64, Date> = HashMap::new();
    for bill in bills {
        if bill.status == BillStatus::Cancelled {
            continue;
        }
        let Some(rule) = bill.billing_rule_id.and_then(|id| rules_by_id.get(&id)) else {
            continue;
        };
        let Some(card_id) = rule.card_account_id else {
            continue;
        };
        if let Ok(due) = Date::parse(&bill.due_date) {
            let closing = previous_closing_date(due, rule.closing_day);
            billed_through_by_card
                .entry(card_id)
                .and_modify(|existing| {
                    if closing > *existing {
                        *existing = closing;
                    }
                })
                .or_insert(closing);
        }
    }

    let card_ids: HashSet<i64> = accounts
        .iter()
        .filter(|a| a.kind == AccountKind::CreditCard)
        .map(|a| a.id)
        .collect();

    let mut unbilled_by_card: HashMap<i64, i64> = HashMap::new();
    for tx in transactions {
        if !card_ids.contains(&tx.account_id)
            || !matches!(
                tx.status,
                TransactionStatus::Tentative | TransactionStatus::Confirmed
            )
        {
            continue;
        }
        let Ok(tx_date) = Date::parse(&tx.occurred_on) else {
            continue;
        };
        if let Some(&billed_through) = billed_through_by_card.get(&tx.account_id)
            && tx_date <= billed_through
        {
            continue;
        }
        match tx.kind {
            TransactionKind::Expense => {
                *unbilled_by_card.entry(tx.account_id).or_insert(0) += tx.amount_yen;
            }
            TransactionKind::Income => {
                *unbilled_by_card.entry(tx.account_id).or_insert(0) -= tx.amount_yen;
            }
            TransactionKind::Transfer => {}
        }
    }
    unbilled_by_card.values().map(|&v| v.max(0)).sum()
}

/// Builds per-bank chronological auto-debit runways and manual payment list.
fn build_bank_runways(
    accounts: &[Account],
    bills: &[Bill],
) -> (Vec<BankRunway>, Vec<ManualBillEvent>) {
    let bank_ids: HashSet<i64> = accounts
        .iter()
        .filter(|a| a.kind == AccountKind::Bank)
        .map(|a| a.id)
        .collect();

    let mut bills_by_bank: HashMap<i64, Vec<&Bill>> = HashMap::new();
    let mut manual_bills: Vec<ManualBillEvent> = Vec::new();
    for bill in bills.iter().filter(|b| b.status == BillStatus::Scheduled) {
        if bill.payment_method == PaymentMethod::AutoDebit
            && let Some(bank_id) = bill.withdrawal_account_id
            && bank_ids.contains(&bank_id)
        {
            bills_by_bank.entry(bank_id).or_default().push(bill);
        } else {
            manual_bills.push(ManualBillEvent {
                bill_id: bill.id,
                title: bill.title.clone(),
                issuer: bill.issuer.clone(),
                due_date: bill.due_date.clone(),
                effective_date: bill.effective_date.clone(),
                amount_yen: bill.amount_yen,
                evidence_url: bill.evidence_url.clone(),
            });
        }
    }
    manual_bills.sort_by(|a, b| {
        a.effective_date
            .cmp(&b.effective_date)
            .then_with(|| a.bill_id.cmp(&b.bill_id))
    });

    let mut bank_runways = Vec::new();
    for account in accounts.iter().filter(|a| a.kind == AccountKind::Bank) {
        let mut bank_bills = bills_by_bank.remove(&account.id).unwrap_or_default();
        bank_bills.sort_by(|a, b| {
            a.effective_date
                .cmp(&b.effective_date)
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut running = account.computed_balance_yen;
        let mut max_shortfall_yen = 0;
        let mut events = Vec::with_capacity(bank_bills.len());
        for bill in bank_bills {
            let balance_before_yen = running;
            running -= bill.amount_yen;
            let balance_after_yen = running;
            let shortfall_yen = if running < 0 { -running } else { 0 };
            max_shortfall_yen = max_shortfall_yen.max(shortfall_yen);
            let effective = Date::parse(&bill.effective_date)
                .or_else(|_| Date::parse(&bill.due_date))
                .unwrap_or(Date {
                    year: 1970,
                    month: 1,
                    day: 1,
                });
            events.push(RunwayEvent {
                bill_id: bill.id,
                title: bill.title.clone(),
                issuer: bill.issuer.clone(),
                due_date: bill.due_date.clone(),
                effective_date: bill.effective_date.clone(),
                amount_yen: bill.amount_yen,
                balance_before_yen,
                balance_after_yen,
                shortfall_yen,
                funding_deadline_at: funding_deadline(
                    effective,
                    account.funding_cutoff_days_before,
                    &account.funding_cutoff_time,
                ),
                retry_deadline_at: account
                    .retry_cutoff_time
                    .as_ref()
                    .map(|t| format!("{effective}T{t}")),
                shortfall_key: format!("money-ledger:shortfall:{}:{effective}", account.id),
                evidence_url: bill.evidence_url.clone(),
            });
        }

        bank_runways.push(BankRunway {
            account_id: account.id,
            account_name: account.name.clone(),
            institution: account.institution.clone(),
            current_balance_yen: account.computed_balance_yen,
            funding_cutoff_days_before: account.funding_cutoff_days_before,
            funding_cutoff_time: account.funding_cutoff_time.clone(),
            retry_cutoff_time: account.retry_cutoff_time.clone(),
            has_shortfall: max_shortfall_yen > 0,
            max_shortfall_yen,
            events,
        });
    }
    (bank_runways, manual_bills)
}

/// Computes cashflow runway, bank-by-bank projected balances, shortfalls, and free cash.
/// Prevents double counting between confirmed credit card bills and card transactions.
#[must_use]
pub fn compute_runway(
    accounts: &[Account],
    billing_rules: &[BillingRule],
    bills: &[Bill],
    transactions: &[Transaction],
) -> RunwayReport {
    let total_bank_cash_yen: i64 = accounts
        .iter()
        .filter(|a| a.kind == AccountKind::Bank)
        .map(|a| a.computed_balance_yen)
        .sum();
    let last_reconciled_at = accounts
        .iter()
        .filter_map(|a| a.anchored_at.as_ref())
        .max()
        .cloned();
    let scheduled_bills_yen: i64 = bills
        .iter()
        .filter(|b| b.status == BillStatus::Scheduled)
        .map(|b| b.amount_yen)
        .sum();
    let unbilled_card_spend_yen =
        compute_unbilled_card_spend(accounts, billing_rules, bills, transactions);
    let total_unpaid_debt_yen = scheduled_bills_yen + unbilled_card_spend_yen;
    let free_cash_yen = total_bank_cash_yen - total_unpaid_debt_yen;
    let (bank_runways, manual_bills) = build_bank_runways(accounts, bills);

    RunwayReport {
        total_bank_cash_yen,
        scheduled_bills_yen,
        unbilled_card_spend_yen,
        total_unpaid_debt_yen,
        free_cash_yen,
        last_reconciled_at,
        bank_runways,
        manual_bills,
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CategoryTotal {
    pub category: String,
    pub amount_yen: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlSummary {
    pub month: String,
    pub total_income_yen: i64,
    pub total_expense_yen: i64,
    pub net_yen: i64,
    pub expenses_by_category: Vec<CategoryTotal>,
    pub income_by_category: Vec<CategoryTotal>,
}

/// Computes monthly PL summary for `YYYY-MM`, excluding inter-account transfers.
#[must_use]
pub fn compute_pl(transactions: &[Transaction], month: &str) -> PlSummary {
    let mut total_income_yen = 0;
    let mut total_expense_yen = 0;
    let mut exp_map: BTreeMap<String, i64> = BTreeMap::new();
    let mut inc_map: BTreeMap<String, i64> = BTreeMap::new();

    for tx in transactions {
        if !tx.occurred_on.starts_with(month)
            || tx.exclude_from_pl
            || tx.status == TransactionStatus::NeedsReview
        {
            continue;
        }
        let cat = if tx.category.trim().is_empty() {
            "未分類".to_owned()
        } else {
            tx.category.clone()
        };
        match tx.kind {
            TransactionKind::Expense => {
                total_expense_yen += tx.amount_yen;
                *exp_map.entry(cat).or_insert(0) += tx.amount_yen;
            }
            TransactionKind::Income => {
                total_income_yen += tx.amount_yen;
                *inc_map.entry(cat).or_insert(0) += tx.amount_yen;
            }
            TransactionKind::Transfer => {}
        }
    }

    let mut expenses_by_category: Vec<CategoryTotal> = exp_map
        .into_iter()
        .map(|(category, amount_yen)| CategoryTotal {
            category,
            amount_yen,
        })
        .collect();
    expenses_by_category.sort_by(|a, b| {
        b.amount_yen
            .cmp(&a.amount_yen)
            .then_with(|| a.category.cmp(&b.category))
    });

    let mut income_by_category: Vec<CategoryTotal> = inc_map
        .into_iter()
        .map(|(category, amount_yen)| CategoryTotal {
            category,
            amount_yen,
        })
        .collect();
    income_by_category.sort_by(|a, b| {
        b.amount_yen
            .cmp(&a.amount_yen)
            .then_with(|| a.category.cmp(&b.category))
    });

    PlSummary {
        month: month.to_owned(),
        total_income_yen,
        total_expense_yen,
        net_yen: total_income_yen - total_expense_yen,
        expenses_by_category,
        income_by_category,
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AccountAssetRow {
    pub account_id: i64,
    pub account_name: String,
    pub kind: AccountKind,
    pub value_yen: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BsSummary {
    pub bank_cash_yen: i64,
    pub cash_and_emoney_yen: i64,
    pub securities_value_yen: i64,
    pub total_assets_yen: i64,
    pub total_liabilities_yen: i64,
    pub net_worth_yen: i64,
    pub assets_by_account: Vec<AccountAssetRow>,
}

/// Computes balance sheet net worth: deposits + cash/e-money + securities market value - unpaid debt.
#[must_use]
pub fn compute_bs(
    accounts: &[Account],
    holdings: &[Holding],
    market_prices: &[MarketPrice],
    runway: &RunwayReport,
) -> BsSummary {
    let price_map: HashMap<&str, &MarketPrice> = market_prices
        .iter()
        .map(|p| (p.symbol.as_str(), p))
        .collect();

    let mut sec_by_account: HashMap<i64, i64> = HashMap::new();
    for h in holdings {
        let val = if let Some(mp) = price_map.get(h.symbol.as_str()) {
            evaluate_holding_yen(h.quantity_micros, mp.price, mp.fx_rate_jpy)
        } else {
            h.market_value_yen
        };
        *sec_by_account.entry(h.account_id).or_insert(0) += val;
    }

    let mut bank_cash_yen = 0;
    let mut cash_and_emoney_yen = 0;
    let mut securities_value_yen = 0;
    let mut assets_by_account = Vec::new();

    for acc in accounts {
        match acc.kind {
            AccountKind::Bank => {
                bank_cash_yen += acc.computed_balance_yen;
                assets_by_account.push(AccountAssetRow {
                    account_id: acc.id,
                    account_name: acc.name.clone(),
                    kind: acc.kind,
                    value_yen: acc.computed_balance_yen,
                });
            }
            AccountKind::Cash | AccountKind::EMoney => {
                cash_and_emoney_yen += acc.computed_balance_yen;
                assets_by_account.push(AccountAssetRow {
                    account_id: acc.id,
                    account_name: acc.name.clone(),
                    kind: acc.kind,
                    value_yen: acc.computed_balance_yen,
                });
            }
            AccountKind::Securities => {
                let sec_val =
                    acc.computed_balance_yen + sec_by_account.get(&acc.id).copied().unwrap_or(0);
                securities_value_yen += sec_val;
                assets_by_account.push(AccountAssetRow {
                    account_id: acc.id,
                    account_name: acc.name.clone(),
                    kind: acc.kind,
                    value_yen: sec_val,
                });
            }
            AccountKind::CreditCard => {}
        }
    }

    let total_assets_yen = bank_cash_yen + cash_and_emoney_yen + securities_value_yen;
    let total_liabilities_yen = runway.total_unpaid_debt_yen;
    let net_worth_yen = total_assets_yen - total_liabilities_yen;

    BsSummary {
        bank_cash_yen,
        cash_and_emoney_yen,
        securities_value_yen,
        total_assets_yen,
        total_liabilities_yen,
        net_worth_yen,
        assets_by_account,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::AssetKind;

    fn sample_bank(id: i64, name: &str, balance: i64, cutoff_days: i32) -> Account {
        Account {
            id,
            name: name.to_owned(),
            kind: AccountKind::Bank,
            institution: Some("Example Bank".to_owned()),
            anchored_balance_yen: balance,
            anchored_at: Some("2026-12-01".to_owned()),
            computed_balance_yen: balance,
            funding_cutoff_days_before: cutoff_days,
            funding_cutoff_time: "23:59".to_owned(),
            retry_cutoff_time: Some("19:00".to_owned()),
            created_at: "2026-12-01T00:00:00Z".to_owned(),
            updated_at: "2026-12-01T00:00:00Z".to_owned(),
        }
    }

    fn sample_card(id: i64, name: &str) -> Account {
        Account {
            id,
            name: name.to_owned(),
            kind: AccountKind::CreditCard,
            institution: Some("Example Card".to_owned()),
            anchored_balance_yen: 0,
            anchored_at: None,
            computed_balance_yen: 0,
            funding_cutoff_days_before: 0,
            funding_cutoff_time: "23:59".to_owned(),
            retry_cutoff_time: None,
            created_at: "2026-12-01T00:00:00Z".to_owned(),
            updated_at: "2026-12-01T00:00:00Z".to_owned(),
        }
    }

    #[test]
    fn empty_data_produces_zero_runway_and_bs() {
        let runway = compute_runway(&[], &[], &[], &[]);
        assert_eq!(runway.total_bank_cash_yen, 0, "empty bank cash");
        assert_eq!(runway.total_unpaid_debt_yen, 0, "empty unpaid debt");
        assert_eq!(runway.free_cash_yen, 0, "empty free cash");
        assert!(runway.bank_runways.is_empty(), "no bank runways");
        let bs = compute_bs(&[], &[], &[], &runway);
        assert_eq!(bs.net_worth_yen, 0, "empty net worth");
    }

    #[test]
    fn runway_detects_shortfall_with_key_and_deadline() {
        let bank = sample_bank(1, "Main Bank", 50_000, 1);
        let bills = vec![
            Bill {
                id: 10,
                title: "Card A Dec".to_owned(),
                issuer: "Card A".to_owned(),
                billing_rule_id: None,
                withdrawal_account_id: Some(1),
                payment_method: PaymentMethod::AutoDebit,
                due_date: "2026-12-27".to_owned(),
                effective_date: "2026-12-28".to_owned(),
                amount_yen: 30_000,
                status: BillStatus::Scheduled,
                source: "mail".to_owned(),
                external_key: None,
                evidence_url: None,
                created_at: String::new(),
                updated_at: String::new(),
            },
            Bill {
                id: 11,
                title: "Utilities Dec".to_owned(),
                issuer: "Example Power".to_owned(),
                billing_rule_id: None,
                withdrawal_account_id: Some(1),
                payment_method: PaymentMethod::AutoDebit,
                due_date: "2026-12-28".to_owned(),
                effective_date: "2026-12-28".to_owned(),
                amount_yen: 40_000,
                status: BillStatus::Scheduled,
                source: "shoebox".to_owned(),
                external_key: None,
                evidence_url: None,
                created_at: String::new(),
                updated_at: String::new(),
            },
        ];

        let runway = compute_runway(&[bank], &[], &bills, &[]);
        assert_eq!(runway.total_bank_cash_yen, 50_000, "bank cash");
        assert_eq!(runway.total_unpaid_debt_yen, 70_000, "unpaid debt");
        assert_eq!(runway.free_cash_yen, -20_000, "negative free cash");
        let br = &runway.bank_runways[0];
        assert!(br.has_shortfall, "shortfall flagged");
        assert_eq!(br.max_shortfall_yen, 20_000, "max shortfall is 20,000");
        assert_eq!(br.events[0].shortfall_yen, 0, "first bill covered");
        assert_eq!(br.events[1].shortfall_yen, 20_000, "second bill short");
        assert_eq!(
            br.events[1].funding_deadline_at, "2026-12-27T23:59",
            "funding deadline is day before 23:59"
        );
        assert_eq!(
            br.events[1].shortfall_key, "money-ledger:shortfall:1:2026-12-28",
            "deterministic shortfall_key"
        );
    }

    #[test]
    fn runway_prevents_double_counting_card_spend_with_confirmed_bill() {
        let bank = sample_bank(1, "Main Bank", 200_000, 1);
        let card = sample_card(2, "Main Card");
        let rule = BillingRule {
            id: 5,
            name: "Main Card Rule".to_owned(),
            card_account_id: Some(2),
            withdrawal_account_id: 1,
            closing_day: 31, // month end
            withdrawal_day: 27,
            shift_to_next_business_day: true,
            default_category: "未分類".to_owned(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        // Confirmed bill for November cycle (closed 2026-11-30, due 2026-12-27)
        let bill = Bill {
            id: 1,
            title: "Main Card Nov".to_owned(),
            issuer: "Main Card".to_owned(),
            billing_rule_id: Some(5),
            withdrawal_account_id: Some(1),
            payment_method: PaymentMethod::AutoDebit,
            due_date: "2026-12-27".to_owned(),
            effective_date: "2026-12-28".to_owned(),
            amount_yen: 60_000,
            status: BillStatus::Scheduled,
            source: "mail".to_owned(),
            external_key: None,
            evidence_url: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let txs = vec![
            // Already covered by Nov bill (occurred_on <= 2026-11-30) -> must NOT be double counted
            Transaction {
                id: 100,
                account_id: 2,
                occurred_on: "2026-11-20".to_owned(),
                kind: TransactionKind::Expense,
                transfer_peer_account_id: None,
                amount_yen: 60_000,
                status: TransactionStatus::Confirmed,
                merchant: "Store Nov".to_owned(),
                category: "食費".to_owned(),
                memo: None,
                source: "mail".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            // Unbilled Dec spending (occurred_on > 2026-11-30) -> MUST be counted
            Transaction {
                id: 101,
                account_id: 2,
                occurred_on: "2026-12-03".to_owned(),
                kind: TransactionKind::Expense,
                transfer_peer_account_id: None,
                amount_yen: 15_000,
                status: TransactionStatus::Tentative,
                merchant: "Store Dec".to_owned(),
                category: "食費".to_owned(),
                memo: None,
                source: "mail".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
        ];

        let runway = compute_runway(&[bank, card], &[rule], &[bill], &txs);
        assert_eq!(runway.scheduled_bills_yen, 60_000, "scheduled bill");
        assert_eq!(
            runway.unbilled_card_spend_yen, 15_000,
            "only post-closing spend counted"
        );
        assert_eq!(
            runway.total_unpaid_debt_yen, 75_000,
            "no double count of Nov 60,000"
        );
        assert_eq!(runway.free_cash_yen, 125_000, "200k - 75k = 125k");
    }

    #[test]
    fn pl_excludes_transfers() {
        let txs = vec![
            Transaction {
                id: 1,
                account_id: 1,
                occurred_on: "2026-12-05".to_owned(),
                kind: TransactionKind::Income,
                transfer_peer_account_id: None,
                amount_yen: 250_000,
                status: TransactionStatus::Confirmed,
                merchant: "Payroll".to_owned(),
                category: "給与".to_owned(),
                memo: None,
                source: "manual".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            Transaction {
                id: 2,
                account_id: 1,
                occurred_on: "2026-12-06".to_owned(),
                kind: TransactionKind::Expense,
                transfer_peer_account_id: None,
                amount_yen: 12_000,
                status: TransactionStatus::Confirmed,
                merchant: "Grocery".to_owned(),
                category: "食費".to_owned(),
                memo: None,
                source: "manual".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            Transaction {
                id: 3,
                account_id: 1,
                occurred_on: "2026-12-06".to_owned(),
                kind: TransactionKind::Transfer,
                transfer_peer_account_id: Some(3),
                amount_yen: 100_000,
                status: TransactionStatus::Confirmed,
                merchant: "Brokerage transfer".to_owned(),
                category: "振替".to_owned(),
                memo: None,
                source: "manual".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
        ];

        let pl = compute_pl(&txs, "2026-12");
        assert_eq!(pl.total_income_yen, 250_000, "income");
        assert_eq!(
            pl.total_expense_yen, 12_000,
            "transfer excluded from expense"
        );
        assert_eq!(pl.net_yen, 238_000, "net PL");
    }

    #[test]
    fn bs_includes_securities_market_value() {
        let bank = sample_bank(1, "Main Bank", 300_000, 0);
        let sec = Account {
            id: 3,
            name: "Brokerage".to_owned(),
            kind: AccountKind::Securities,
            institution: Some("Example Sec".to_owned()),
            anchored_balance_yen: 50_000,
            anchored_at: Some("2026-12-01".to_owned()),
            computed_balance_yen: 50_000,
            funding_cutoff_days_before: 0,
            funding_cutoff_time: "23:59".to_owned(),
            retry_cutoff_time: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let holding = Holding {
            id: 1,
            account_id: 3,
            asset_kind: AssetKind::ForeignStock,
            symbol: "VTI".to_owned(),
            name: "Example ETF".to_owned(),
            quantity: "2".to_owned(),
            quantity_micros: 2_000_000,
            currency: "USD".to_owned(),
            unit_price: None,
            fx_rate_jpy: None,
            market_value_yen: 0,
            price_as_of: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let price = MarketPrice {
            symbol: "VTI".to_owned(),
            price: 300.0,
            currency: "USD".to_owned(),
            fx_rate_jpy: 150.0,
            as_of: "2026-12-07".to_owned(),
            updated_at: String::new(),
        };
        let runway = compute_runway(&[bank.clone(), sec.clone()], &[], &[], &[]);
        let bs = compute_bs(&[bank, sec], &[holding], &[price], &runway);
        assert_eq!(
            bs.securities_value_yen, 140_000,
            "securities cash + holdings"
        );
        assert_eq!(bs.total_assets_yen, 440_000, "total assets");
        assert_eq!(bs.net_worth_yen, 440_000, "net worth");
    }

    #[test]
    fn account_balance_respects_anchor_date_and_transfers() {
        let bank = sample_bank(1, "Bank A", 100_000, 0);
        let txs = vec![
            // On anchor date -> ignored
            Transaction {
                id: 1,
                account_id: 1,
                occurred_on: "2026-12-01".to_owned(),
                kind: TransactionKind::Expense,
                transfer_peer_account_id: None,
                amount_yen: 99_999,
                status: TransactionStatus::Confirmed,
                merchant: "Old".to_owned(),
                category: "食費".to_owned(),
                memo: None,
                source: "manual".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            // After anchor date -> applied
            Transaction {
                id: 2,
                account_id: 1,
                occurred_on: "2026-12-02".to_owned(),
                kind: TransactionKind::Expense,
                transfer_peer_account_id: None,
                amount_yen: 5_000,
                status: TransactionStatus::Confirmed,
                merchant: "Lunch".to_owned(),
                category: "食費".to_owned(),
                memo: None,
                source: "manual".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            // Incoming transfer after anchor date -> +20,000
            Transaction {
                id: 3,
                account_id: 2,
                occurred_on: "2026-12-03".to_owned(),
                kind: TransactionKind::Transfer,
                transfer_peer_account_id: Some(1),
                amount_yen: 20_000,
                status: TransactionStatus::Confirmed,
                merchant: "Transfer in".to_owned(),
                category: "振替".to_owned(),
                memo: None,
                source: "manual".to_owned(),
                external_key: None,
                evidence_url: None,
                exclude_from_pl: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
        ];
        assert_eq!(
            compute_account_balance(&bank, &txs),
            115_000,
            "100k - 5k + 20k = 115k"
        );
    }
}
