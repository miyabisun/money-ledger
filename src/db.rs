//! `SQLite` ledger database in WAL mode with 0600 file permissions and `PRAGMA user_version` schema management.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Mutex, MutexGuard},
};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::{
    analytics::{
        BsSummary, PlSummary, RunwayReport, compute_account_balance, compute_bs, compute_pl,
        compute_runway,
    },
    calendar::{Date, effective_business_day, validate_hhmm, validate_year_month},
    domain::{
        Account, AccountKind, AccountMapping, AssetKind, BalanceAnchorUpdate, Bill, BillStatus,
        BillingRule, CategoryRule, Holding, HoldingTrade, ImportProvider, MarketPrice, NewAccount,
        NewAccountMapping, NewBill, NewBillingRule, NewCategoryRule, NewHolding, NewTransaction,
        PatchAccount, PatchBill, PatchBillingRule, PatchHolding, PatchTransaction, PaymentMethod,
        ResolveReviewAction, ResolveReviewRequest, ReviewCandidate, ReviewItem, TradeSide,
        Transaction, TransactionKind, TransactionStatus, UpsertMarketPrice, evaluate_holding_yen,
        format_quantity_micros, match_category, parse_quantity_micros, validate_billing_day,
        validate_currency, validate_url,
    },
    error::Error,
    importer::{
        ImportAction, ImportReport, ReconcileContext, parse_moneyforward, parse_moneytree,
        plan_import,
    },
};

const SCHEMA_VERSION: i64 = 2;
const NOW_SQL: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

const SCHEMA_V1_SQL: &str = "BEGIN;
CREATE TABLE accounts (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('bank', 'credit_card', 'securities', 'cash', 'e_money')),
    institution TEXT,
    anchored_balance_yen INTEGER NOT NULL DEFAULT 0,
    anchored_at TEXT,
    funding_cutoff_days_before INTEGER NOT NULL DEFAULT 0,
    funding_cutoff_time TEXT NOT NULL DEFAULT '23:59',
    retry_cutoff_time TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE TABLE billing_rules (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    card_account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    withdrawal_account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    closing_day INTEGER NOT NULL,
    withdrawal_day INTEGER NOT NULL,
    shift_to_next_business_day INTEGER NOT NULL DEFAULT 1,
    default_category TEXT NOT NULL DEFAULT '未分類',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE TABLE bills (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    issuer TEXT NOT NULL DEFAULT '',
    billing_rule_id INTEGER REFERENCES billing_rules(id) ON DELETE SET NULL,
    withdrawal_account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    payment_method TEXT NOT NULL CHECK (payment_method IN ('auto_debit', 'manual_payment')),
    due_date TEXT NOT NULL,
    effective_date TEXT NOT NULL,
    amount_yen INTEGER NOT NULL CHECK (amount_yen > 0),
    status TEXT NOT NULL CHECK (status IN ('scheduled', 'paid', 'cancelled')),
    source TEXT NOT NULL DEFAULT 'manual',
    external_key TEXT UNIQUE,
    evidence_url TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX idx_bills_effective ON bills(effective_date, status);
CREATE TABLE transactions (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    occurred_on TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('expense', 'income', 'transfer')),
    transfer_peer_account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    amount_yen INTEGER NOT NULL CHECK (amount_yen > 0),
    status TEXT NOT NULL CHECK (status IN ('tentative', 'confirmed', 'needs_review')),
    merchant TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL DEFAULT '未分類',
    memo TEXT,
    source TEXT NOT NULL DEFAULT 'manual',
    external_key TEXT UNIQUE,
    evidence_url TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX idx_tx_occurred ON transactions(occurred_on DESC, id DESC);
CREATE TABLE category_rules (
    id INTEGER PRIMARY KEY,
    pattern TEXT NOT NULL,
    category TEXT NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE TABLE holdings (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    asset_kind TEXT NOT NULL CHECK (asset_kind IN ('jp_stock', 'foreign_stock', 'mutual_fund')),
    symbol TEXT NOT NULL,
    name TEXT NOT NULL,
    quantity_micros INTEGER NOT NULL CHECK (quantity_micros >= 0),
    currency TEXT NOT NULL DEFAULT 'JPY',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE(account_id, symbol)
);
CREATE TABLE holding_trades (
    id INTEGER PRIMARY KEY,
    external_key TEXT NOT NULL UNIQUE,
    holding_id INTEGER NOT NULL REFERENCES holdings(id) ON DELETE CASCADE,
    side TEXT NOT NULL CHECK (side IN ('buy', 'sell')),
    quantity_micros INTEGER NOT NULL CHECK (quantity_micros > 0),
    traded_on TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE TABLE market_prices (
    symbol TEXT PRIMARY KEY,
    price REAL NOT NULL CHECK (price >= 0),
    currency TEXT NOT NULL DEFAULT 'JPY',
    fx_rate_jpy REAL NOT NULL DEFAULT 1.0 CHECK (fx_rate_jpy > 0),
    as_of TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
PRAGMA user_version = 1;
COMMIT;";

const SCHEMA_V2_MIGRATION_SQL: &str = "BEGIN;
ALTER TABLE transactions ADD COLUMN exclude_from_pl INTEGER NOT NULL DEFAULT 0;
CREATE TABLE account_mappings (
    id INTEGER PRIMARY KEY,
    provider TEXT NOT NULL CHECK (provider IN ('moneytree', 'moneyforward')),
    external_account_key TEXT NOT NULL,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE(provider, external_account_key)
);
CREATE TABLE imported_keys (
    external_key TEXT PRIMARY KEY,
    transaction_id INTEGER NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX idx_imported_keys_tx ON imported_keys(transaction_id);
CREATE TABLE reconciliation_candidates (
    id INTEGER PRIMARY KEY,
    transaction_id INTEGER NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    candidate_transaction_id INTEGER NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    reason TEXT NOT NULL,
    amount_diff_yen INTEGER NOT NULL,
    date_diff_days INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE(transaction_id, candidate_transaction_id)
);
CREATE INDEX idx_reconcile_cand_tx ON reconciliation_candidates(transaction_id);
CREATE TABLE ledger_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
PRAGMA user_version = 2;
COMMIT;";

#[derive(Debug, Default)]
pub struct BillFilter {
    pub status: Option<BillStatus>,
    pub withdrawal_account_id: Option<i64>,
    pub query: Option<String>,
}

#[derive(Debug, Default)]
pub struct TransactionFilter {
    pub account_id: Option<i64>,
    pub kind: Option<TransactionKind>,
    pub status: Option<TransactionStatus>,
    pub month: Option<String>,
    pub query: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct IngestResult {
    pub created: usize,
    pub updated: usize,
    pub items: Vec<Transaction>,
}

#[derive(Debug, Serialize)]
pub struct TradeResult {
    pub applied: bool,
    pub holding: Holding,
}

#[derive(Debug, Serialize)]
pub struct FullExport {
    pub exported_at: String,
    pub accounts: Vec<Account>,
    pub billing_rules: Vec<BillingRule>,
    pub bills: Vec<Bill>,
    pub transactions: Vec<Transaction>,
    pub category_rules: Vec<CategoryRule>,
    pub holdings: Vec<Holding>,
    pub market_prices: Vec<MarketPrice>,
}

pub struct Store {
    connection: Mutex<Connection>,
}

impl Store {
    /// Opens or creates the `SQLite` database in WAL mode with `0600` permissions on Unix.
    ///
    /// # Errors
    /// Returns an error if the directory/file cannot be created or `SQLite` initialization fails.
    pub fn open(path: &Path) -> Result<Self, Error> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(path)?;

        let connection = Connection::open(path)?;
        Self::init(connection)
    }

    /// Opens an in-memory `SQLite` database for tests.
    ///
    /// # Errors
    /// Returns an error if schema creation fails.
    pub fn open_in_memory() -> Result<Self, Error> {
        let connection = Connection::open_in_memory()?;
        Self::init_inner(connection, false)
    }

    fn init(connection: Connection) -> Result<Self, Error> {
        Self::init_inner(connection, true)
    }

    fn init_inner(connection: Connection, require_wal: bool) -> Result<Self, Error> {
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        connection.execute_batch("PRAGMA foreign_keys = ON;")?;
        if require_wal {
            let mode: String =
                connection.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
            if !mode.eq_ignore_ascii_case("wal") {
                tracing::error!(%mode, "SQLite refused WAL mode");
                return Err(Error::Unavailable);
            }
        }
        let version: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => {
                connection.execute_batch(SCHEMA_V1_SQL)?;
                connection.execute_batch(SCHEMA_V2_MIGRATION_SQL)?;
            }
            1 => connection.execute_batch(SCHEMA_V2_MIGRATION_SQL)?,
            SCHEMA_VERSION => {}
            other => {
                tracing::error!(
                    schema_version = other,
                    "unsupported database schema version"
                );
                return Err(Error::Unavailable);
            }
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // ---------------- Accounts ----------------

    pub(crate) fn list_accounts(&self) -> Result<Vec<Account>, Error> {
        let conn = self.conn();
        list_accounts_tx(&conn)
    }

    pub(crate) fn get_account(&self, id: i64) -> Result<Account, Error> {
        let conn = self.conn();
        let txs = list_all_transactions_tx(&conn)?;
        let mut acc = get_account_raw_tx(&conn, id)?;
        acc.computed_balance_yen = compute_account_balance(&acc, &txs);
        Ok(acc)
    }

    pub(crate) fn create_account(&self, input: &NewAccount) -> Result<Account, Error> {
        input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        conn.execute(
            "INSERT INTO accounts (
                name, kind, institution, anchored_balance_yen, anchored_at,
                funding_cutoff_days_before, funding_cutoff_time, retry_cutoff_time
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                input.name.trim(),
                input.kind.as_str(),
                trim_opt(input.institution.as_deref()),
                input.anchored_balance_yen,
                trim_opt(input.anchored_at.as_deref()),
                input.funding_cutoff_days_before,
                input.funding_cutoff_time,
                trim_opt(input.retry_cutoff_time.as_deref()),
            ],
        )?;
        let id = conn.last_insert_rowid();
        let txs = list_all_transactions_tx(&conn)?;
        let mut acc = get_account_raw_tx(&conn, id)?;
        acc.computed_balance_yen = compute_account_balance(&acc, &txs);
        Ok(acc)
    }

    pub(crate) fn update_account(&self, id: i64, patch: &PatchAccount) -> Result<Account, Error> {
        let conn = self.conn();
        let mut cur = get_account_raw_tx(&conn, id)?;
        if let Some(ref name) = patch.name {
            if name.trim().is_empty() {
                return Err(Error::Invalid("name must not be empty".to_owned()));
            }
            name.trim().clone_into(&mut cur.name);
        }
        if let Some(kind) = patch.kind {
            cur.kind = kind;
        }
        if let Some(ref inst) = patch.institution {
            cur.institution = trim_opt(inst.as_deref());
        }
        if let Some(bal) = patch.anchored_balance_yen {
            cur.anchored_balance_yen = bal;
        }
        if let Some(ref at) = patch.anchored_at {
            if let Some(val) = trim_opt(at.as_deref()) {
                Date::parse_prefix(&val).map_err(Error::Invalid)?;
                cur.anchored_at = Some(val);
            } else {
                cur.anchored_at = None;
            }
        }
        if let Some(days) = patch.funding_cutoff_days_before {
            if !(0..=14).contains(&days) {
                return Err(Error::Invalid(
                    "funding_cutoff_days_before must be 0..=14".to_owned(),
                ));
            }
            cur.funding_cutoff_days_before = days;
        }
        if let Some(ref time) = patch.funding_cutoff_time {
            validate_hhmm(time).map_err(Error::Invalid)?;
            cur.funding_cutoff_time.clone_from(time);
        }
        if let Some(ref retry) = patch.retry_cutoff_time {
            if let Some(val) = trim_opt(retry.as_deref()) {
                validate_hhmm(&val).map_err(Error::Invalid)?;
                cur.retry_cutoff_time = Some(val);
            } else {
                cur.retry_cutoff_time = None;
            }
        }

        conn.execute(
            &format!(
                "UPDATE accounts SET
                    name = ?1, kind = ?2, institution = ?3,
                    anchored_balance_yen = ?4, anchored_at = ?5,
                    funding_cutoff_days_before = ?6, funding_cutoff_time = ?7,
                    retry_cutoff_time = ?8, updated_at = ({NOW_SQL})
                 WHERE id = ?9"
            ),
            params![
                cur.name,
                cur.kind.as_str(),
                cur.institution,
                cur.anchored_balance_yen,
                cur.anchored_at,
                cur.funding_cutoff_days_before,
                cur.funding_cutoff_time,
                cur.retry_cutoff_time,
                id,
            ],
        )?;
        let txs = list_all_transactions_tx(&conn)?;
        let mut acc = get_account_raw_tx(&conn, id)?;
        acc.computed_balance_yen = compute_account_balance(&acc, &txs);
        Ok(acc)
    }

    pub(crate) fn update_account_balance(
        &self,
        id: i64,
        update: &BalanceAnchorUpdate,
    ) -> Result<Account, Error> {
        let conn = self.conn();
        let _ = get_account_raw_tx(&conn, id)?;
        let anchored_at = match trim_opt(update.anchored_at.as_deref()) {
            Some(val) => {
                Date::parse_prefix(&val).map_err(Error::Invalid)?;
                val
            }
            None => conn.query_row(&format!("SELECT {NOW_SQL}"), [], |r| r.get(0))?,
        };
        conn.execute(
            &format!(
                "UPDATE accounts SET anchored_balance_yen = ?1, anchored_at = ?2, updated_at = ({NOW_SQL}) WHERE id = ?3"
            ),
            params![update.anchored_balance_yen, anchored_at, id],
        )?;
        let txs = list_all_transactions_tx(&conn)?;
        let mut acc = get_account_raw_tx(&conn, id)?;
        acc.computed_balance_yen = compute_account_balance(&acc, &txs);
        Ok(acc)
    }

    pub(crate) fn delete_account(&self, id: i64) -> Result<(), Error> {
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM accounts WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("account {id} not found")));
        }
        Ok(())
    }

    // ---------------- Billing Rules ----------------

    pub(crate) fn list_billing_rules(&self) -> Result<Vec<BillingRule>, Error> {
        let conn = self.conn();
        list_billing_rules_tx(&conn)
    }

    pub(crate) fn create_billing_rule(&self, input: &NewBillingRule) -> Result<BillingRule, Error> {
        input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        ensure_account_exists(&conn, input.withdrawal_account_id)?;
        if let Some(card_id) = input.card_account_id {
            ensure_account_exists(&conn, card_id)?;
        }
        conn.execute(
            "INSERT INTO billing_rules (
                name, card_account_id, withdrawal_account_id,
                closing_day, withdrawal_day, shift_to_next_business_day, default_category
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                input.name.trim(),
                input.card_account_id,
                input.withdrawal_account_id,
                i64::from(input.closing_day),
                i64::from(input.withdrawal_day),
                i64::from(input.shift_to_next_business_day),
                default_if_blank(&input.default_category, "未分類"),
            ],
        )?;
        let id = conn.last_insert_rowid();
        get_billing_rule_tx(&conn, id)
    }

    pub(crate) fn update_billing_rule(
        &self,
        id: i64,
        patch: &PatchBillingRule,
    ) -> Result<BillingRule, Error> {
        let conn = self.conn();
        let mut cur = get_billing_rule_tx(&conn, id)?;
        if let Some(ref name) = patch.name {
            if name.trim().is_empty() {
                return Err(Error::Invalid("name must not be empty".to_owned()));
            }
            name.trim().clone_into(&mut cur.name);
        }
        if let Some(card) = patch.card_account_id {
            if let Some(cid) = card {
                ensure_account_exists(&conn, cid)?;
            }
            cur.card_account_id = card;
        }
        if let Some(w_id) = patch.withdrawal_account_id {
            ensure_account_exists(&conn, w_id)?;
            cur.withdrawal_account_id = w_id;
        }
        if let Some(cd) = patch.closing_day {
            validate_billing_day("closing_day", cd).map_err(Error::Invalid)?;
            cur.closing_day = cd;
        }
        if let Some(wd) = patch.withdrawal_day {
            validate_billing_day("withdrawal_day", wd).map_err(Error::Invalid)?;
            cur.withdrawal_day = wd;
        }
        if let Some(shift) = patch.shift_to_next_business_day {
            cur.shift_to_next_business_day = shift;
        }
        if let Some(ref cat) = patch.default_category {
            cur.default_category = default_if_blank(cat, "未分類");
        }
        conn.execute(
            &format!(
                "UPDATE billing_rules SET
                    name = ?1, card_account_id = ?2, withdrawal_account_id = ?3,
                    closing_day = ?4, withdrawal_day = ?5, shift_to_next_business_day = ?6,
                    default_category = ?7, updated_at = ({NOW_SQL})
                 WHERE id = ?8"
            ),
            params![
                cur.name,
                cur.card_account_id,
                cur.withdrawal_account_id,
                i64::from(cur.closing_day),
                i64::from(cur.withdrawal_day),
                i64::from(cur.shift_to_next_business_day),
                cur.default_category,
                id,
            ],
        )?;
        get_billing_rule_tx(&conn, id)
    }

    pub(crate) fn delete_billing_rule(&self, id: i64) -> Result<(), Error> {
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM billing_rules WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("billing_rule {id} not found")));
        }
        Ok(())
    }

    // ---------------- Bills ----------------

    pub(crate) fn list_bills(&self, filter: &BillFilter) -> Result<Vec<Bill>, Error> {
        let conn = self.conn();
        let all = list_all_bills_tx(&conn)?;
        let q = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        Ok(all
            .into_iter()
            .filter(|b| filter.status.is_none_or(|s| b.status == s))
            .filter(|b| {
                filter
                    .withdrawal_account_id
                    .is_none_or(|id| b.withdrawal_account_id == Some(id))
            })
            .filter(|b| {
                q.as_ref().is_none_or(|needle| {
                    b.title.to_lowercase().contains(needle)
                        || b.issuer.to_lowercase().contains(needle)
                        || b.source.to_lowercase().contains(needle)
                })
            })
            .collect())
    }

    pub(crate) fn upsert_bill(&self, input: &NewBill) -> Result<(Bill, bool), Error> {
        let due = input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();

        let rule = match input.billing_rule_id {
            Some(rid) => Some(get_billing_rule_tx(&conn, rid)?),
            None => None,
        };
        let withdrawal_account_id = input
            .withdrawal_account_id
            .or_else(|| rule.as_ref().map(|r| r.withdrawal_account_id));
        if let Some(wid) = withdrawal_account_id {
            ensure_account_exists(&conn, wid)?;
        }
        let shift = input.shift_to_next_business_day.unwrap_or_else(|| {
            rule.as_ref()
                .map_or(input.payment_method == PaymentMethod::AutoDebit, |r| {
                    r.shift_to_next_business_day
                })
        });
        let effective = effective_business_day(due, shift).to_string();
        let ext_key = trim_opt(input.external_key.as_deref());

        if let Some(ref key) = ext_key {
            let existing_id: Option<i64> = conn
                .query_row("SELECT id FROM bills WHERE external_key = ?1", [key], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(id) = existing_id {
                conn.execute(
                    &format!(
                        "UPDATE bills SET
                            title = ?1, issuer = ?2, billing_rule_id = ?3,
                            withdrawal_account_id = ?4, payment_method = ?5,
                            due_date = ?6, effective_date = ?7, amount_yen = ?8,
                            status = ?9, source = ?10, evidence_url = ?11,
                            updated_at = ({NOW_SQL})
                         WHERE id = ?12"
                    ),
                    params![
                        input.title.trim(),
                        input.issuer.trim(),
                        input.billing_rule_id,
                        withdrawal_account_id,
                        input.payment_method.as_str(),
                        input.due_date,
                        effective,
                        input.amount_yen,
                        input.status.as_str(),
                        default_if_blank(&input.source, "manual"),
                        trim_opt(input.evidence_url.as_deref()),
                        id,
                    ],
                )?;
                return Ok((get_bill_tx(&conn, id)?, false));
            }
        }

        conn.execute(
            "INSERT INTO bills (
                title, issuer, billing_rule_id, withdrawal_account_id, payment_method,
                due_date, effective_date, amount_yen, status, source, external_key, evidence_url
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                input.title.trim(),
                input.issuer.trim(),
                input.billing_rule_id,
                withdrawal_account_id,
                input.payment_method.as_str(),
                input.due_date,
                effective,
                input.amount_yen,
                input.status.as_str(),
                default_if_blank(&input.source, "manual"),
                ext_key,
                trim_opt(input.evidence_url.as_deref()),
            ],
        )?;
        let id = conn.last_insert_rowid();
        Ok((get_bill_tx(&conn, id)?, true))
    }

    pub(crate) fn update_bill(&self, id: i64, patch: &PatchBill) -> Result<Bill, Error> {
        let conn = self.conn();
        let mut cur = get_bill_tx(&conn, id)?;
        if let Some(ref title) = patch.title {
            if title.trim().is_empty() {
                return Err(Error::Invalid("title must not be empty".to_owned()));
            }
            title.trim().clone_into(&mut cur.title);
        }
        if let Some(ref issuer) = patch.issuer {
            issuer.trim().clone_into(&mut cur.issuer);
        }
        if let Some(rid) = patch.billing_rule_id {
            if let Some(r) = rid {
                let _ = get_billing_rule_tx(&conn, r)?;
            }
            cur.billing_rule_id = rid;
        }
        if let Some(wid) = patch.withdrawal_account_id {
            if let Some(w) = wid {
                ensure_account_exists(&conn, w)?;
            }
            cur.withdrawal_account_id = wid;
        }
        if let Some(pm) = patch.payment_method {
            cur.payment_method = pm;
        }
        if let Some(ref due_str) = patch.due_date {
            let due = Date::parse(due_str).map_err(Error::Invalid)?;
            let shift = match cur.billing_rule_id {
                Some(rid) => get_billing_rule_tx(&conn, rid)?.shift_to_next_business_day,
                None => cur.payment_method == PaymentMethod::AutoDebit,
            };
            cur.due_date.clone_from(due_str);
            cur.effective_date = effective_business_day(due, shift).to_string();
        }
        if let Some(amt) = patch.amount_yen {
            if amt <= 0 {
                return Err(Error::Invalid("amount_yen must be positive".to_owned()));
            }
            cur.amount_yen = amt;
        }
        if let Some(status) = patch.status {
            cur.status = status;
        }
        if let Some(ref source) = patch.source {
            cur.source = default_if_blank(source, "manual");
        }
        if let Some(ref url) = patch.evidence_url {
            if let Some(u) = trim_opt(url.as_deref()) {
                validate_url(&u).map_err(Error::Invalid)?;
                cur.evidence_url = Some(u);
            } else {
                cur.evidence_url = None;
            }
        }
        conn.execute(
            &format!(
                "UPDATE bills SET
                    title = ?1, issuer = ?2, billing_rule_id = ?3,
                    withdrawal_account_id = ?4, payment_method = ?5,
                    due_date = ?6, effective_date = ?7, amount_yen = ?8,
                    status = ?9, source = ?10, evidence_url = ?11,
                    updated_at = ({NOW_SQL})
                 WHERE id = ?12"
            ),
            params![
                cur.title,
                cur.issuer,
                cur.billing_rule_id,
                cur.withdrawal_account_id,
                cur.payment_method.as_str(),
                cur.due_date,
                cur.effective_date,
                cur.amount_yen,
                cur.status.as_str(),
                cur.source,
                cur.evidence_url,
                id,
            ],
        )?;
        get_bill_tx(&conn, id)
    }

    pub(crate) fn delete_bill(&self, id: i64) -> Result<(), Error> {
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM bills WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("bill {id} not found")));
        }
        Ok(())
    }

    // ---------------- Transactions ----------------

    pub(crate) fn list_transactions(
        &self,
        filter: &TransactionFilter,
    ) -> Result<Vec<Transaction>, Error> {
        let conn = self.conn();
        let all = list_all_transactions_tx(&conn)?;
        let q = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        Ok(all
            .into_iter()
            .filter(|t| {
                filter
                    .account_id
                    .is_none_or(|id| t.account_id == id || t.transfer_peer_account_id == Some(id))
            })
            .filter(|t| filter.kind.is_none_or(|k| t.kind == k))
            .filter(|t| filter.status.is_none_or(|s| t.status == s))
            .filter(|t| {
                filter
                    .month
                    .as_deref()
                    .is_none_or(|m| t.occurred_on.starts_with(m))
            })
            .filter(|t| {
                q.as_ref().is_none_or(|needle| {
                    t.merchant.to_lowercase().contains(needle)
                        || t.category.to_lowercase().contains(needle)
                        || t.memo
                            .as_deref()
                            .is_some_and(|m| m.to_lowercase().contains(needle))
                        || t.source.to_lowercase().contains(needle)
                })
            })
            .collect())
    }

    pub(crate) fn get_transaction(&self, id: i64) -> Result<Transaction, Error> {
        let conn = self.conn();
        get_transaction_tx(&conn, id)
    }

    pub(crate) fn upsert_transaction(
        &self,
        input: &NewTransaction,
    ) -> Result<(Transaction, bool), Error> {
        input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        upsert_transaction_tx(&conn, input)
    }

    pub(crate) fn ingest_transactions(
        &self,
        items: &[NewTransaction],
    ) -> Result<IngestResult, Error> {
        for item in items {
            item.validate().map_err(Error::Invalid)?;
        }
        let conn = self.conn();
        let mut created = 0;
        let mut updated = 0;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let (tx, is_new) = upsert_transaction_tx(&conn, item)?;
            if is_new {
                created += 1;
            } else {
                updated += 1;
            }
            out.push(tx);
        }
        Ok(IngestResult {
            created,
            updated,
            items: out,
        })
    }

    pub(crate) fn update_transaction(
        &self,
        id: i64,
        patch: &PatchTransaction,
    ) -> Result<Transaction, Error> {
        let conn = self.conn();
        let mut cur = get_transaction_tx(&conn, id)?;
        if let Some(acc) = patch.account_id {
            ensure_account_exists(&conn, acc)?;
            cur.account_id = acc;
        }
        if let Some(ref date) = patch.occurred_on {
            Date::parse(date).map_err(Error::Invalid)?;
            cur.occurred_on.clone_from(date);
        }
        if let Some(kind) = patch.kind {
            cur.kind = kind;
        }
        if let Some(peer) = patch.transfer_peer_account_id {
            if let Some(pid) = peer {
                ensure_account_exists(&conn, pid)?;
            }
            cur.transfer_peer_account_id = peer;
        }
        if let Some(amt) = patch.amount_yen {
            if amt <= 0 {
                return Err(Error::Invalid("amount_yen must be positive".to_owned()));
            }
            cur.amount_yen = amt;
        }
        if let Some(status) = patch.status {
            cur.status = status;
        }
        if let Some(ref merchant) = patch.merchant {
            merchant.trim().clone_into(&mut cur.merchant);
        }
        if let Some(ref cat) = patch.category {
            cur.category = default_if_blank(cat, "未分類");
        }
        if let Some(ref memo) = patch.memo {
            cur.memo = trim_opt(memo.as_deref());
        }
        if let Some(ref source) = patch.source {
            cur.source = default_if_blank(source, "manual");
        }
        if let Some(ref url) = patch.evidence_url {
            if let Some(u) = trim_opt(url.as_deref()) {
                validate_url(&u).map_err(Error::Invalid)?;
                cur.evidence_url = Some(u);
            } else {
                cur.evidence_url = None;
            }
        }
        // Re-validate transfer invariant after patch
        match cur.kind {
            TransactionKind::Transfer => {
                if cur.transfer_peer_account_id == Some(cur.account_id) {
                    return Err(Error::Invalid(
                        "transfer_peer_account_id must differ from account_id".to_owned(),
                    ));
                }
            }
            TransactionKind::Expense | TransactionKind::Income => {
                cur.transfer_peer_account_id = None;
            }
        }
        conn.execute(
            &format!(
                "UPDATE transactions SET
                    account_id = ?1, occurred_on = ?2, kind = ?3,
                    transfer_peer_account_id = ?4, amount_yen = ?5,
                    status = ?6, merchant = ?7, category = ?8,
                    memo = ?9, source = ?10, evidence_url = ?11,
                    updated_at = ({NOW_SQL})
                 WHERE id = ?12"
            ),
            params![
                cur.account_id,
                cur.occurred_on,
                cur.kind.as_str(),
                cur.transfer_peer_account_id,
                cur.amount_yen,
                cur.status.as_str(),
                cur.merchant,
                cur.category,
                cur.memo,
                cur.source,
                cur.evidence_url,
                id,
            ],
        )?;
        get_transaction_tx(&conn, id)
    }

    pub(crate) fn delete_transaction(&self, id: i64) -> Result<(), Error> {
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM transactions WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("transaction {id} not found")));
        }
        Ok(())
    }

    // ---------------- Category Rules ----------------

    pub(crate) fn list_category_rules(&self) -> Result<Vec<CategoryRule>, Error> {
        let conn = self.conn();
        list_category_rules_tx(&conn)
    }

    pub(crate) fn create_category_rule(
        &self,
        input: &NewCategoryRule,
    ) -> Result<CategoryRule, Error> {
        input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        conn.execute(
            "INSERT INTO category_rules (pattern, category, priority) VALUES (?1, ?2, ?3)",
            params![input.pattern.trim(), input.category.trim(), input.priority],
        )?;
        let id = conn.last_insert_rowid();
        conn.query_row(
            "SELECT id, pattern, category, priority, created_at FROM category_rules WHERE id = ?1",
            [id],
            row_to_category_rule,
        )
        .map_err(Error::from)
    }

    pub(crate) fn delete_category_rule(&self, id: i64) -> Result<(), Error> {
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM category_rules WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("category_rule {id} not found")));
        }
        Ok(())
    }

    // ---------------- Account Mappings & Statement Imports ----------------

    pub(crate) fn list_account_mappings(
        &self,
        provider: Option<ImportProvider>,
    ) -> Result<Vec<AccountMapping>, Error> {
        let conn = self.conn();
        let all = list_account_mappings_tx(&conn)?;
        Ok(match provider {
            Some(p) => all.into_iter().filter(|m| m.provider == p).collect(),
            None => all,
        })
    }

    pub(crate) fn upsert_account_mapping(
        &self,
        input: &NewAccountMapping,
    ) -> Result<AccountMapping, Error> {
        input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        ensure_account_exists(&conn, input.account_id)?;
        let key = input.external_account_key.trim();
        conn.execute(
            &format!(
                "INSERT INTO account_mappings (provider, external_account_key, account_id, updated_at)
                 VALUES (?1, ?2, ?3, ({NOW_SQL}))
                 ON CONFLICT(provider, external_account_key) DO UPDATE SET
                    account_id = excluded.account_id,
                    updated_at = ({NOW_SQL})"
            ),
            params![input.provider.as_str(), key, input.account_id],
        )?;
        conn.query_row(
            "SELECT id, provider, external_account_key, account_id, created_at, updated_at
             FROM account_mappings WHERE provider = ?1 AND external_account_key = ?2",
            params![input.provider.as_str(), key],
            row_to_account_mapping,
        )
        .map_err(Error::from)
    }

    pub(crate) fn delete_account_mapping(&self, id: i64) -> Result<(), Error> {
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM account_mappings WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("account_mapping {id} not found")));
        }
        Ok(())
    }

    pub(crate) fn import_statement(
        &self,
        provider: ImportProvider,
        bytes: &[u8],
        filename: Option<&str>,
        dry_run: bool,
    ) -> Result<ImportReport, Error> {
        let rows = match provider {
            ImportProvider::Moneytree => parse_moneytree(bytes, filename),
            ImportProvider::Moneyforward => parse_moneyforward(bytes),
        }
        .map_err(Error::Invalid)?;

        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;

        let accounts = list_accounts_tx(&tx)?;
        let billing_rules = list_billing_rules_tx(&tx)?;
        let bills = list_all_bills_tx(&tx)?;
        let existing_transactions = list_all_transactions_tx(&tx)?;
        let existing_external_keys = list_all_external_keys_tx(&tx)?;
        let category_rules = list_category_rules_tx(&tx)?;
        let account_mappings = list_account_mappings_tx(&tx)?;

        let ctx = ReconcileContext {
            accounts: &accounts,
            billing_rules: &billing_rules,
            bills: &bills,
            existing_transactions: &existing_transactions,
            existing_external_keys: &existing_external_keys,
            category_rules: &category_rules,
            account_mappings: &account_mappings,
        };

        let mut plan = plan_import(provider, dry_run, &rows, &ctx);
        if dry_run {
            plan.report.last_reconciled_at = get_ledger_meta_tx(&tx, "last_reconciled_at")?;
            return Ok(plan.report);
        }

        if !plan.report.unmapped_accounts.is_empty() {
            let names: Vec<&str> = plan
                .report
                .unmapped_accounts
                .iter()
                .map(|u| u.external_account_key.as_str())
                .collect();
            return Err(Error::Invalid(format!(
                "未登録の口座名があります。口座マッピングを設定してから再実行してください: {}",
                names.join(", ")
            )));
        }

        for action in &plan.actions {
            apply_import_action_tx(&tx, action)?;
        }

        let now_ts: String = tx.query_row(&format!("SELECT {NOW_SQL}"), [], |r| r.get(0))?;
        tx.execute(
            &format!(
                "INSERT INTO ledger_meta (key, value, updated_at)
                 VALUES ('last_reconciled_at', ?1, ({NOW_SQL}))
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = ({NOW_SQL})"
            ),
            [&now_ts],
        )?;
        tx.commit()?;
        plan.report.last_reconciled_at = Some(now_ts);
        Ok(plan.report)
    }

    pub(crate) fn list_review_items(&self) -> Result<Vec<ReviewItem>, Error> {
        let conn = self.conn();
        let all_txs = list_all_transactions_tx(&conn)?;
        let tx_by_id: HashMap<i64, Transaction> =
            all_txs.iter().cloned().map(|t| (t.id, t)).collect();

        let mut stmt = conn.prepare(
            "SELECT transaction_id, candidate_transaction_id, reason, amount_diff_yen, date_diff_days
             FROM reconciliation_candidates
             ORDER BY transaction_id DESC, ABS(amount_diff_yen) ASC, ABS(date_diff_days) ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        let mut cand_map: HashMap<i64, Vec<ReviewCandidate>> = HashMap::new();
        for row in rows {
            let (tx_id, cand_id, reason, amount_diff_yen, date_diff_days) = row?;
            if let Some(candidate) = tx_by_id.get(&cand_id).cloned() {
                cand_map.entry(tx_id).or_default().push(ReviewCandidate {
                    candidate_transaction_id: cand_id,
                    reason,
                    amount_diff_yen,
                    date_diff_days,
                    candidate,
                });
            }
        }

        let items = all_txs
            .into_iter()
            .filter(|t| t.status == TransactionStatus::NeedsReview)
            .map(|transaction| {
                let candidates = cand_map.remove(&transaction.id).unwrap_or_default();
                ReviewItem {
                    transaction,
                    candidates,
                }
            })
            .collect();
        Ok(items)
    }

    pub(crate) fn resolve_review(
        &self,
        id: i64,
        req: &ResolveReviewRequest,
    ) -> Result<Transaction, Error> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let review_tx = get_transaction_tx(&tx, id)?;
        if review_tx.status != TransactionStatus::NeedsReview {
            return Err(Error::Invalid(format!(
                "transaction {id} is not in needs_review status"
            )));
        }

        let result = match req.action {
            ResolveReviewAction::ConfirmSeparate => {
                tx.execute(
                    &format!(
                        "UPDATE transactions SET status = 'confirmed', updated_at = ({NOW_SQL}) WHERE id = ?1"
                    ),
                    [id],
                )?;
                tx.execute(
                    "DELETE FROM reconciliation_candidates WHERE transaction_id = ?1",
                    [id],
                )?;
                get_transaction_tx(&tx, id)?
            }
            ResolveReviewAction::Merge => {
                let target_id = req.target_transaction_id.ok_or_else(|| {
                    Error::Invalid("target_transaction_id is required for merge".to_owned())
                })?;
                if target_id == id {
                    return Err(Error::Invalid(
                        "target_transaction_id must differ from transaction id".to_owned(),
                    ));
                }
                let target = get_transaction_tx(&tx, target_id)?;
                let merged_merchant = if review_tx.merchant.trim().is_empty() {
                    target.merchant.clone()
                } else {
                    review_tx.merchant.clone()
                };
                let merged_category = if (target.category.trim().is_empty()
                    || target.category == "未分類")
                    && !review_tx.category.trim().is_empty()
                    && review_tx.category != "未分類"
                {
                    review_tx.category.clone()
                } else {
                    target.category.clone()
                };

                tx.execute(
                    &format!(
                        "UPDATE transactions SET
                            status = 'confirmed',
                            occurred_on = ?1,
                            amount_yen = ?2,
                            merchant = ?3,
                            category = ?4,
                            updated_at = ({NOW_SQL})
                         WHERE id = ?5"
                    ),
                    params![
                        review_tx.occurred_on,
                        review_tx.amount_yen,
                        merged_merchant,
                        merged_category,
                        target_id,
                    ],
                )?;
                tx.execute(
                    "UPDATE imported_keys SET transaction_id = ?1 WHERE transaction_id = ?2",
                    params![target_id, id],
                )?;
                if let Some(ref ext) = review_tx.external_key {
                    tx.execute(
                        "INSERT OR IGNORE INTO imported_keys (external_key, transaction_id) VALUES (?1, ?2)",
                        params![ext, target_id],
                    )?;
                }
                tx.execute("DELETE FROM transactions WHERE id = ?1", [id])?;
                get_transaction_tx(&tx, target_id)?
            }
        };

        tx.commit()?;
        Ok(result)
    }

    // ---------------- Holdings & Market Prices ----------------

    pub(crate) fn list_holdings(&self) -> Result<Vec<Holding>, Error> {
        let conn = self.conn();
        list_holdings_tx(&conn)
    }

    pub(crate) fn get_holding(&self, id: i64) -> Result<Holding, Error> {
        let conn = self.conn();
        get_holding_tx(&conn, id)
    }

    pub(crate) fn create_holding(&self, input: &NewHolding) -> Result<Holding, Error> {
        let micros = input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        let acc = get_account_raw_tx(&conn, input.account_id)?;
        if acc.kind != AccountKind::Securities {
            return Err(Error::Invalid(
                "holding account_id must refer to a securities account".to_owned(),
            ));
        }
        let symbol = input.symbol.trim().to_uppercase();
        let currency = input.currency.trim().to_uppercase();
        conn.execute(
            "INSERT INTO holdings (account_id, asset_kind, symbol, name, quantity_micros, currency)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                input.account_id,
                input.asset_kind.as_str(),
                symbol,
                input.name.trim(),
                micros,
                currency,
            ],
        )?;
        let id = conn.last_insert_rowid();
        get_holding_tx(&conn, id)
    }

    pub(crate) fn update_holding(&self, id: i64, patch: &PatchHolding) -> Result<Holding, Error> {
        let conn = self.conn();
        let mut cur = get_holding_tx(&conn, id)?;
        if let Some(kind) = patch.asset_kind {
            cur.asset_kind = kind;
        }
        if let Some(ref name) = patch.name {
            if name.trim().is_empty() {
                return Err(Error::Invalid("name must not be empty".to_owned()));
            }
            name.trim().clone_into(&mut cur.name);
        }
        if let Some(ref qty) = patch.quantity {
            cur.quantity_micros = parse_quantity_micros(qty).map_err(Error::Invalid)?;
        }
        if let Some(ref currency) = patch.currency {
            validate_currency(currency).map_err(Error::Invalid)?;
            cur.currency = currency.trim().to_uppercase();
        }
        conn.execute(
            &format!(
                "UPDATE holdings SET asset_kind = ?1, name = ?2, quantity_micros = ?3, currency = ?4, updated_at = ({NOW_SQL}) WHERE id = ?5"
            ),
            params![
                cur.asset_kind.as_str(),
                cur.name,
                cur.quantity_micros,
                cur.currency,
                id,
            ],
        )?;
        get_holding_tx(&conn, id)
    }

    pub(crate) fn delete_holding(&self, id: i64) -> Result<(), Error> {
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM holdings WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("holding {id} not found")));
        }
        Ok(())
    }

    /// Applies an idempotent holding trade identified by `external_key`.
    pub(crate) fn apply_holding_trade(&self, trade: &HoldingTrade) -> Result<TradeResult, Error> {
        let qty_micros = trade.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        let acc = get_account_raw_tx(&conn, trade.account_id)?;
        if acc.kind != AccountKind::Securities {
            return Err(Error::Invalid(
                "trade account_id must refer to a securities account".to_owned(),
            ));
        }

        let ext_key = trade.external_key.trim();
        if let Some(holding_id) = conn
            .query_row(
                "SELECT holding_id FROM holding_trades WHERE external_key = ?1",
                [ext_key],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(TradeResult {
                applied: false,
                holding: get_holding_tx(&conn, holding_id)?,
            });
        }

        let symbol = trade.symbol.trim().to_uppercase();
        let currency = trade.currency.trim().to_uppercase();
        let existing: Option<(i64, i64)> = conn
            .query_row(
                "SELECT id, quantity_micros FROM holdings WHERE account_id = ?1 AND symbol = ?2",
                params![trade.account_id, symbol],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let holding_id = if let Some((hid, cur_micros)) = existing {
            let next_micros = match trade.side {
                TradeSide::Buy => cur_micros
                    .checked_add(qty_micros)
                    .ok_or_else(|| Error::Invalid("quantity overflow".to_owned()))?,
                TradeSide::Sell => {
                    if cur_micros < qty_micros {
                        return Err(Error::Invalid(
                            "sell quantity exceeds current holding".to_owned(),
                        ));
                    }
                    cur_micros - qty_micros
                }
            };
            conn.execute(
                &format!(
                    "UPDATE holdings SET quantity_micros = ?1, updated_at = ({NOW_SQL}) WHERE id = ?2"
                ),
                params![next_micros, hid],
            )?;
            hid
        } else {
            if trade.side == TradeSide::Sell {
                return Err(Error::Invalid(
                    "cannot sell a holding that does not exist".to_owned(),
                ));
            }
            let name = trade
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&symbol);
            conn.execute(
                "INSERT INTO holdings (account_id, asset_kind, symbol, name, quantity_micros, currency)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    trade.account_id,
                    trade.asset_kind.as_str(),
                    symbol,
                    name,
                    qty_micros,
                    currency,
                ],
            )?;
            conn.last_insert_rowid()
        };

        let side_str = match trade.side {
            TradeSide::Buy => "buy",
            TradeSide::Sell => "sell",
        };
        conn.execute(
            "INSERT INTO holding_trades (external_key, holding_id, side, quantity_micros, traded_on)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![ext_key, holding_id, side_str, qty_micros, trade.traded_on],
        )?;

        Ok(TradeResult {
            applied: true,
            holding: get_holding_tx(&conn, holding_id)?,
        })
    }

    pub(crate) fn list_market_prices(&self) -> Result<Vec<MarketPrice>, Error> {
        let conn = self.conn();
        list_market_prices_tx(&conn)
    }

    pub(crate) fn upsert_market_price(
        &self,
        input: &UpsertMarketPrice,
    ) -> Result<MarketPrice, Error> {
        input.validate().map_err(Error::Invalid)?;
        let conn = self.conn();
        let symbol = input.symbol.trim().to_uppercase();
        let currency = input.currency.trim().to_uppercase();
        conn.execute(
            &format!(
                "INSERT INTO market_prices (symbol, price, currency, fx_rate_jpy, as_of, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ({NOW_SQL}))
                 ON CONFLICT(symbol) DO UPDATE SET
                    price = excluded.price,
                    currency = excluded.currency,
                    fx_rate_jpy = excluded.fx_rate_jpy,
                    as_of = excluded.as_of,
                    updated_at = ({NOW_SQL})"
            ),
            params![
                symbol,
                input.price,
                currency,
                input.fx_rate_jpy,
                input.as_of
            ],
        )?;
        conn.query_row(
            "SELECT symbol, price, currency, fx_rate_jpy, as_of, updated_at FROM market_prices WHERE symbol = ?1",
            [symbol],
            row_to_market_price,
        )
        .map_err(Error::from)
    }

    // ---------------- Analytics & Exports ----------------

    pub(crate) fn runway(&self) -> Result<RunwayReport, Error> {
        let conn = self.conn();
        let accounts = list_accounts_tx(&conn)?;
        let rules = list_billing_rules_tx(&conn)?;
        let bills = list_all_bills_tx(&conn)?;
        let txs = list_all_transactions_tx(&conn)?;
        let mut report = compute_runway(&accounts, &rules, &bills, &txs);
        if let Some(meta_ts) = get_ledger_meta_tx(&conn, "last_reconciled_at")? {
            let take_meta = report
                .last_reconciled_at
                .as_deref()
                .is_none_or(|cur| meta_ts.as_str() > cur);
            if take_meta {
                report.last_reconciled_at = Some(meta_ts);
            }
        }
        Ok(report)
    }

    pub(crate) fn summary_pl(&self, month: &str) -> Result<PlSummary, Error> {
        validate_year_month(month).map_err(Error::Invalid)?;
        let conn = self.conn();
        let txs = list_all_transactions_tx(&conn)?;
        Ok(compute_pl(&txs, month))
    }

    pub(crate) fn summary_bs(&self) -> Result<BsSummary, Error> {
        let conn = self.conn();
        let accounts = list_accounts_tx(&conn)?;
        let rules = list_billing_rules_tx(&conn)?;
        let bills = list_all_bills_tx(&conn)?;
        let txs = list_all_transactions_tx(&conn)?;
        let holdings = list_holdings_tx(&conn)?;
        let prices = list_market_prices_tx(&conn)?;
        let runway = compute_runway(&accounts, &rules, &bills, &txs);
        Ok(compute_bs(&accounts, &holdings, &prices, &runway))
    }

    pub(crate) fn export_json(&self) -> Result<FullExport, Error> {
        let conn = self.conn();
        let exported_at: String = conn.query_row(&format!("SELECT {NOW_SQL}"), [], |r| r.get(0))?;
        Ok(FullExport {
            exported_at,
            accounts: list_accounts_tx(&conn)?,
            billing_rules: list_billing_rules_tx(&conn)?,
            bills: list_all_bills_tx(&conn)?,
            transactions: list_all_transactions_tx(&conn)?,
            category_rules: list_category_rules_tx(&conn)?,
            holdings: list_holdings_tx(&conn)?,
            market_prices: list_market_prices_tx(&conn)?,
        })
    }

    pub(crate) fn export_csv(&self) -> Result<String, Error> {
        let conn = self.conn();
        let accounts = list_accounts_tx(&conn)?;
        let acc_names: HashMap<i64, String> =
            accounts.into_iter().map(|a| (a.id, a.name)).collect();
        let txs = list_all_transactions_tx(&conn)?;
        let mut out = String::from(
            "id,occurred_on,account_id,account_name,kind,transfer_peer_account_id,amount_yen,status,merchant,category,memo,source,external_key,evidence_url\n",
        );
        for tx in txs {
            let acc_name = acc_names.get(&tx.account_id).map_or("", String::as_str);
            let peer = tx
                .transfer_peer_account_id
                .map_or_else(String::new, |id| id.to_string());
            let row = [
                tx.id.to_string(),
                tx.occurred_on,
                tx.account_id.to_string(),
                acc_name.to_owned(),
                tx.kind.as_str().to_owned(),
                peer,
                tx.amount_yen.to_string(),
                tx.status.as_str().to_owned(),
                tx.merchant,
                tx.category,
                tx.memo.unwrap_or_default(),
                tx.source,
                tx.external_key.unwrap_or_default(),
                tx.evidence_url.unwrap_or_default(),
            ];
            for (idx, field) in row.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&csv_escape(field));
            }
            out.push('\n');
        }
        Ok(out)
    }

    /// Executes `VACUUM INTO` to produce a consistent backup snapshot while the server runs.
    ///
    /// # Errors
    /// Returns an error if `SQLite` cannot write to `target`.
    pub fn vacuum_into(&self, target: &Path) -> Result<(), Error> {
        let conn = self.conn();
        let path_str = target
            .to_str()
            .ok_or_else(|| Error::Invalid("non-UTF-8 backup path".to_owned()))?;
        conn.execute("VACUUM INTO ?1", [path_str])?;
        Ok(())
    }
}

fn csv_escape(field: &str) -> String {
    let needs_quote =
        field.contains(',') || field.contains('"') || field.contains('\n') || field.contains('\r');
    if !needs_quote {
        return field.to_owned();
    }
    let escaped = field.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

fn trim_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

fn default_if_blank(s: &str, fallback: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn ensure_account_exists(conn: &Connection, id: i64) -> Result<(), Error> {
    let exists: Option<i64> = conn
        .query_row("SELECT id FROM accounts WHERE id = ?1", [id], |r| r.get(0))
        .optional()?;
    if exists.is_none() {
        return Err(Error::Invalid(format!("account {id} does not exist")));
    }
    Ok(())
}

fn upsert_transaction_tx(
    conn: &Connection,
    input: &NewTransaction,
) -> Result<(Transaction, bool), Error> {
    ensure_account_exists(conn, input.account_id)?;
    if let Some(peer) = input.transfer_peer_account_id {
        ensure_account_exists(conn, peer)?;
    }
    let rules = list_category_rules_tx(conn)?;
    let category = {
        let trimmed = input.category.trim();
        if trimmed.is_empty() || trimmed == "未分類" {
            match_category(&input.merchant, input.memo.as_deref(), &rules)
                .unwrap_or_else(|| "未分類".to_owned())
        } else {
            trimmed.to_owned()
        }
    };
    let ext_key = trim_opt(input.external_key.as_deref());
    if let Some(ref key) = ext_key {
        let existing_id: Option<i64> = conn
            .query_row(
                "SELECT id FROM transactions WHERE external_key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing_id {
            conn.execute(
                &format!(
                    "UPDATE transactions SET
                        account_id = ?1, occurred_on = ?2, kind = ?3,
                        transfer_peer_account_id = ?4, amount_yen = ?5,
                        status = ?6, merchant = ?7, category = ?8,
                        memo = ?9, source = ?10, evidence_url = ?11,
                        updated_at = ({NOW_SQL})
                     WHERE id = ?12"
                ),
                params![
                    input.account_id,
                    input.occurred_on,
                    input.kind.as_str(),
                    input.transfer_peer_account_id,
                    input.amount_yen,
                    input.status.as_str(),
                    input.merchant.trim(),
                    category,
                    trim_opt(input.memo.as_deref()),
                    default_if_blank(&input.source, "manual"),
                    trim_opt(input.evidence_url.as_deref()),
                    id,
                ],
            )?;
            return Ok((get_transaction_tx(conn, id)?, false));
        }
    }
    conn.execute(
        "INSERT INTO transactions (
            account_id, occurred_on, kind, transfer_peer_account_id, amount_yen,
            status, merchant, category, memo, source, external_key, evidence_url
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            input.account_id,
            input.occurred_on,
            input.kind.as_str(),
            input.transfer_peer_account_id,
            input.amount_yen,
            input.status.as_str(),
            input.merchant.trim(),
            category,
            trim_opt(input.memo.as_deref()),
            default_if_blank(&input.source, "manual"),
            ext_key,
            trim_opt(input.evidence_url.as_deref()),
        ],
    )?;
    let id = conn.last_insert_rowid();
    Ok((get_transaction_tx(conn, id)?, true))
}

fn get_account_raw_tx(conn: &Connection, id: i64) -> Result<Account, Error> {
    conn.query_row(
        "SELECT id, name, kind, institution, anchored_balance_yen, anchored_at,
                funding_cutoff_days_before, funding_cutoff_time, retry_cutoff_time,
                created_at, updated_at
         FROM accounts WHERE id = ?1",
        [id],
        row_to_account,
    )
    .map_err(Error::from)
}

fn list_accounts_tx(conn: &Connection) -> Result<Vec<Account>, Error> {
    let txs = list_all_transactions_tx(conn)?;
    let mut stmt = conn.prepare(
        "SELECT id, name, kind, institution, anchored_balance_yen, anchored_at,
                funding_cutoff_days_before, funding_cutoff_time, retry_cutoff_time,
                created_at, updated_at
         FROM accounts ORDER BY id ASC",
    )?;
    let rows = stmt.query_map([], row_to_account)?;
    let mut accounts = Vec::new();
    for row in rows {
        let mut acc = row?;
        acc.computed_balance_yen = compute_account_balance(&acc, &txs);
        accounts.push(acc);
    }
    Ok(accounts)
}

fn get_billing_rule_tx(conn: &Connection, id: i64) -> Result<BillingRule, Error> {
    conn.query_row(
        "SELECT id, name, card_account_id, withdrawal_account_id, closing_day,
                withdrawal_day, shift_to_next_business_day, default_category,
                created_at, updated_at
         FROM billing_rules WHERE id = ?1",
        [id],
        row_to_billing_rule,
    )
    .map_err(Error::from)
}

fn list_billing_rules_tx(conn: &Connection) -> Result<Vec<BillingRule>, Error> {
    let mut stmt = conn.prepare(
        "SELECT id, name, card_account_id, withdrawal_account_id, closing_day,
                withdrawal_day, shift_to_next_business_day, default_category,
                created_at, updated_at
         FROM billing_rules ORDER BY id ASC",
    )?;
    let rows = stmt.query_map([], row_to_billing_rule)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Error::from)
}

fn get_bill_tx(conn: &Connection, id: i64) -> Result<Bill, Error> {
    conn.query_row(
        "SELECT id, title, issuer, billing_rule_id, withdrawal_account_id, payment_method,
                due_date, effective_date, amount_yen, status, source, external_key,
                evidence_url, created_at, updated_at
         FROM bills WHERE id = ?1",
        [id],
        row_to_bill,
    )
    .map_err(Error::from)
}

fn list_all_bills_tx(conn: &Connection) -> Result<Vec<Bill>, Error> {
    let mut stmt = conn.prepare(
        "SELECT id, title, issuer, billing_rule_id, withdrawal_account_id, payment_method,
                due_date, effective_date, amount_yen, status, source, external_key,
                evidence_url, created_at, updated_at
         FROM bills ORDER BY effective_date ASC, id ASC",
    )?;
    let rows = stmt.query_map([], row_to_bill)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Error::from)
}

fn get_transaction_tx(conn: &Connection, id: i64) -> Result<Transaction, Error> {
    conn.query_row(
        "SELECT id, account_id, occurred_on, kind, transfer_peer_account_id, amount_yen,
                status, merchant, category, memo, source, external_key, evidence_url,
                exclude_from_pl, created_at, updated_at
         FROM transactions WHERE id = ?1",
        [id],
        row_to_transaction,
    )
    .map_err(Error::from)
}

fn list_all_transactions_tx(conn: &Connection) -> Result<Vec<Transaction>, Error> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, occurred_on, kind, transfer_peer_account_id, amount_yen,
                status, merchant, category, memo, source, external_key, evidence_url,
                exclude_from_pl, created_at, updated_at
         FROM transactions ORDER BY occurred_on DESC, id DESC",
    )?;
    let rows = stmt.query_map([], row_to_transaction)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Error::from)
}

fn apply_import_action_tx(tx: &Connection, action: &ImportAction) -> Result<(), Error> {
    match action {
        ImportAction::SettleBill { bill_id } => {
            tx.execute(
                &format!(
                    "UPDATE bills SET status = 'paid', updated_at = ({NOW_SQL}) WHERE id = ?1"
                ),
                [bill_id],
            )?;
        }
        ImportAction::PromoteTentative(promo) => {
            tx.execute(
                &format!(
                    "UPDATE transactions SET
                        status = 'confirmed',
                        occurred_on = ?1,
                        merchant = ?2,
                        category = COALESCE(?3, category),
                        updated_at = ({NOW_SQL})
                     WHERE id = ?4"
                ),
                params![
                    promo.occurred_on,
                    promo.merchant,
                    promo.category,
                    promo.target_transaction_id,
                ],
            )?;
            tx.execute(
                "INSERT INTO imported_keys (external_key, transaction_id) VALUES (?1, ?2)",
                params![promo.external_key, promo.target_transaction_id],
            )?;
        }
        ImportAction::Insert(ins) => {
            tx.execute(
                "INSERT INTO transactions (
                    account_id, occurred_on, kind, transfer_peer_account_id, amount_yen,
                    status, merchant, category, memo, source, external_key, exclude_from_pl
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    ins.account_id,
                    ins.occurred_on,
                    ins.kind.as_str(),
                    ins.transfer_peer_account_id,
                    ins.amount_yen,
                    ins.status.as_str(),
                    ins.merchant,
                    ins.category,
                    ins.memo,
                    ins.source,
                    ins.external_key,
                    i64::from(ins.exclude_from_pl),
                ],
            )?;
            let new_tx_id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO imported_keys (external_key, transaction_id) VALUES (?1, ?2)",
                params![ins.external_key, new_tx_id],
            )?;
            for extra in &ins.extra_keys {
                tx.execute(
                    "INSERT INTO imported_keys (external_key, transaction_id) VALUES (?1, ?2)",
                    params![extra, new_tx_id],
                )?;
            }
            for cand in &ins.review_candidates {
                tx.execute(
                    "INSERT INTO reconciliation_candidates (
                        transaction_id, candidate_transaction_id, reason,
                        amount_diff_yen, date_diff_days
                    ) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        new_tx_id,
                        cand.candidate_transaction_id,
                        cand.reason,
                        cand.amount_diff_yen,
                        cand.date_diff_days,
                    ],
                )?;
            }
        }
    }
    Ok(())
}

fn get_ledger_meta_tx(conn: &Connection, key: &str) -> Result<Option<String>, Error> {
    conn.query_row("SELECT value FROM ledger_meta WHERE key = ?1", [key], |r| {
        r.get(0)
    })
    .optional()
    .map_err(Error::from)
}

fn list_account_mappings_tx(conn: &Connection) -> Result<Vec<AccountMapping>, Error> {
    let mut stmt = conn.prepare(
        "SELECT id, provider, external_account_key, account_id, created_at, updated_at
         FROM account_mappings ORDER BY provider ASC, external_account_key ASC",
    )?;
    let rows = stmt.query_map([], row_to_account_mapping)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Error::from)
}

fn list_all_external_keys_tx(conn: &Connection) -> Result<HashSet<String>, Error> {
    let mut keys = HashSet::new();
    let mut stmt1 = conn.prepare(
        "SELECT external_key FROM transactions WHERE external_key IS NOT NULL AND external_key != ''",
    )?;
    for row in stmt1.query_map([], |r| r.get::<_, String>(0))? {
        keys.insert(row?);
    }
    let mut stmt2 = conn.prepare("SELECT external_key FROM imported_keys")?;
    for row in stmt2.query_map([], |r| r.get::<_, String>(0))? {
        keys.insert(row?);
    }
    Ok(keys)
}

fn row_to_account_mapping(row: &Row<'_>) -> rusqlite::Result<AccountMapping> {
    let provider_str: String = row.get(1)?;
    let provider = ImportProvider::parse(&provider_str).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, msg.into())
    })?;
    Ok(AccountMapping {
        id: row.get(0)?,
        provider,
        external_account_key: row.get(2)?,
        account_id: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn list_category_rules_tx(conn: &Connection) -> Result<Vec<CategoryRule>, Error> {
    let mut stmt = conn.prepare(
        "SELECT id, pattern, category, priority, created_at
         FROM category_rules ORDER BY priority DESC, id ASC",
    )?;
    let rows = stmt.query_map([], row_to_category_rule)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Error::from)
}

fn list_market_prices_tx(conn: &Connection) -> Result<Vec<MarketPrice>, Error> {
    let mut stmt = conn.prepare(
        "SELECT symbol, price, currency, fx_rate_jpy, as_of, updated_at
         FROM market_prices ORDER BY symbol ASC",
    )?;
    let rows = stmt.query_map([], row_to_market_price)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Error::from)
}

fn get_holding_tx(conn: &Connection, id: i64) -> Result<Holding, Error> {
    let prices: HashMap<String, MarketPrice> = list_market_prices_tx(conn)?
        .into_iter()
        .map(|p| (p.symbol.clone(), p))
        .collect();
    let mut h = conn.query_row(
        "SELECT id, account_id, asset_kind, symbol, name, quantity_micros, currency, created_at, updated_at
         FROM holdings WHERE id = ?1",
        [id],
        row_to_holding,
    )?;
    enrich_holding(&mut h, &prices);
    Ok(h)
}

fn list_holdings_tx(conn: &Connection) -> Result<Vec<Holding>, Error> {
    let prices: HashMap<String, MarketPrice> = list_market_prices_tx(conn)?
        .into_iter()
        .map(|p| (p.symbol.clone(), p))
        .collect();
    let mut stmt = conn.prepare(
        "SELECT id, account_id, asset_kind, symbol, name, quantity_micros, currency, created_at, updated_at
         FROM holdings ORDER BY account_id ASC, symbol ASC",
    )?;
    let rows = stmt.query_map([], row_to_holding)?;
    let mut holdings = Vec::new();
    for row in rows {
        let mut h = row?;
        enrich_holding(&mut h, &prices);
        holdings.push(h);
    }
    Ok(holdings)
}

fn enrich_holding(h: &mut Holding, prices: &HashMap<String, MarketPrice>) {
    if let Some(mp) = prices.get(&h.symbol) {
        h.unit_price = Some(mp.price);
        h.fx_rate_jpy = Some(mp.fx_rate_jpy);
        h.market_value_yen = evaluate_holding_yen(h.quantity_micros, mp.price, mp.fx_rate_jpy);
        h.price_as_of = Some(mp.as_of.clone());
    }
}

fn row_to_account(row: &Row<'_>) -> rusqlite::Result<Account> {
    let kind_str: String = row.get(2)?;
    let kind = AccountKind::parse(&kind_str).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, msg.into())
    })?;
    let anchored_balance_yen: i64 = row.get(4)?;
    Ok(Account {
        id: row.get(0)?,
        name: row.get(1)?,
        kind,
        institution: row.get(3)?,
        anchored_balance_yen,
        anchored_at: row.get(5)?,
        computed_balance_yen: anchored_balance_yen,
        funding_cutoff_days_before: row.get(6)?,
        funding_cutoff_time: row.get(7)?,
        retry_cutoff_time: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn row_to_billing_rule(row: &Row<'_>) -> rusqlite::Result<BillingRule> {
    let closing: i64 = row.get(4)?;
    let withdrawal: i64 = row.get(5)?;
    let shift: i64 = row.get(6)?;
    Ok(BillingRule {
        id: row.get(0)?,
        name: row.get(1)?,
        card_account_id: row.get(2)?,
        withdrawal_account_id: row.get(3)?,
        closing_day: closing as u8,
        withdrawal_day: withdrawal as u8,
        shift_to_next_business_day: shift != 0,
        default_category: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn row_to_bill(row: &Row<'_>) -> rusqlite::Result<Bill> {
    let pm_str: String = row.get(5)?;
    let payment_method = PaymentMethod::parse(&pm_str).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, msg.into())
    })?;
    let status_str: String = row.get(9)?;
    let status = BillStatus::parse(&status_str).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, msg.into())
    })?;
    Ok(Bill {
        id: row.get(0)?,
        title: row.get(1)?,
        issuer: row.get(2)?,
        billing_rule_id: row.get(3)?,
        withdrawal_account_id: row.get(4)?,
        payment_method,
        due_date: row.get(6)?,
        effective_date: row.get(7)?,
        amount_yen: row.get(8)?,
        status,
        source: row.get(10)?,
        external_key: row.get(11)?,
        evidence_url: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

fn row_to_transaction(row: &Row<'_>) -> rusqlite::Result<Transaction> {
    let kind_str: String = row.get(3)?;
    let kind = TransactionKind::parse(&kind_str).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, msg.into())
    })?;
    let status_str: String = row.get(6)?;
    let status = TransactionStatus::parse(&status_str).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, msg.into())
    })?;
    let exclude_from_pl: i64 = row.get(13)?;
    Ok(Transaction {
        id: row.get(0)?,
        account_id: row.get(1)?,
        occurred_on: row.get(2)?,
        kind,
        transfer_peer_account_id: row.get(4)?,
        amount_yen: row.get(5)?,
        status,
        merchant: row.get(7)?,
        category: row.get(8)?,
        memo: row.get(9)?,
        source: row.get(10)?,
        external_key: row.get(11)?,
        evidence_url: row.get(12)?,
        exclude_from_pl: exclude_from_pl != 0,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

fn row_to_category_rule(row: &Row<'_>) -> rusqlite::Result<CategoryRule> {
    Ok(CategoryRule {
        id: row.get(0)?,
        pattern: row.get(1)?,
        category: row.get(2)?,
        priority: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn row_to_holding(row: &Row<'_>) -> rusqlite::Result<Holding> {
    let kind_str: String = row.get(2)?;
    let asset_kind = AssetKind::parse(&kind_str).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, msg.into())
    })?;
    let quantity_micros: i64 = row.get(5)?;
    Ok(Holding {
        id: row.get(0)?,
        account_id: row.get(1)?,
        asset_kind,
        symbol: row.get(3)?,
        name: row.get(4)?,
        quantity: format_quantity_micros(quantity_micros),
        quantity_micros,
        currency: row.get(6)?,
        unit_price: None,
        fx_rate_jpy: None,
        market_value_yen: 0,
        price_as_of: None,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn row_to_market_price(row: &Row<'_>) -> rusqlite::Result<MarketPrice> {
    Ok(MarketPrice {
        symbol: row.get(0)?,
        price: row.get(1)?,
        currency: row.get(2)?,
        fx_rate_jpy: row.get(3)?,
        as_of: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_key_upsert_and_trade_idempotency() {
        let store = Store::open_in_memory().unwrap();
        let bank = store
            .create_account(&NewAccount {
                name: "Main Bank".to_owned(),
                kind: AccountKind::Bank,
                institution: Some("Example Bank".to_owned()),
                anchored_balance_yen: 100_000,
                anchored_at: Some("2026-12-01".to_owned()),
                funding_cutoff_days_before: 1,
                funding_cutoff_time: "23:59".to_owned(),
                retry_cutoff_time: None,
            })
            .unwrap();
        let sec = store
            .create_account(&NewAccount {
                name: "Sec Account".to_owned(),
                kind: AccountKind::Securities,
                institution: None,
                anchored_balance_yen: 0,
                anchored_at: None,
                funding_cutoff_days_before: 0,
                funding_cutoff_time: "23:59".to_owned(),
                retry_cutoff_time: None,
            })
            .unwrap();

        // Category rule auto-applies
        store
            .create_category_rule(&NewCategoryRule {
                pattern: "Coffee".to_owned(),
                category: "カフェ".to_owned(),
                priority: 5,
            })
            .unwrap();

        let tx_in = NewTransaction {
            account_id: bank.id,
            occurred_on: "2026-12-05".to_owned(),
            kind: TransactionKind::Expense,
            transfer_peer_account_id: None,
            amount_yen: 600,
            status: TransactionStatus::Tentative,
            merchant: "Example Coffee".to_owned(),
            category: String::new(),
            memo: None,
            source: "mail".to_owned(),
            external_key: Some("mail:tx:1".to_owned()),
            evidence_url: None,
        };
        let (tx1, created1) = store.upsert_transaction(&tx_in).unwrap();
        assert!(created1, "first insert creates");
        assert_eq!(tx1.category, "カフェ", "auto-categorized");

        let mut tx_in2 = tx_in;
        tx_in2.amount_yen = 650;
        tx_in2.status = TransactionStatus::Confirmed;
        let (tx2, created2) = store.upsert_transaction(&tx_in2).unwrap();
        assert!(!created2, "same external_key updates");
        assert_eq!(tx2.id, tx1.id, "same row id");
        assert_eq!(tx2.amount_yen, 650, "amount updated");

        // Bill upsert with business day shift (2026-12-06 Sunday -> 2026-12-07 Monday)
        let bill_in = NewBill {
            title: "Card Dec".to_owned(),
            issuer: "Example Card".to_owned(),
            billing_rule_id: None,
            withdrawal_account_id: Some(bank.id),
            payment_method: PaymentMethod::AutoDebit,
            due_date: "2026-12-06".to_owned(),
            shift_to_next_business_day: Some(true),
            amount_yen: 25_000,
            status: BillStatus::Scheduled,
            source: "mail".to_owned(),
            external_key: Some("mail:bill:1".to_owned()),
            evidence_url: None,
        };
        let (b1, bc1) = store.upsert_bill(&bill_in).unwrap();
        assert!(bc1, "bill created");
        assert_eq!(b1.effective_date, "2026-12-07", "shifted to Monday");
        let (b2, bc2) = store.upsert_bill(&bill_in).unwrap();
        assert!(!bc2, "bill updated idempotently");
        assert_eq!(b2.id, b1.id, "same bill id");

        // Holding trade idempotency
        let trade = HoldingTrade {
            account_id: sec.id,
            asset_kind: AssetKind::MutualFund,
            symbol: "FUND-A".to_owned(),
            name: Some("Example Index Fund".to_owned()),
            currency: "JPY".to_owned(),
            side: TradeSide::Buy,
            quantity: "12.5".to_owned(),
            traded_on: "2026-12-05".to_owned(),
            external_key: "trade:1".to_owned(),
        };
        let r1 = store.apply_holding_trade(&trade).unwrap();
        assert!(r1.applied, "first trade applied");
        assert_eq!(r1.holding.quantity, "12.5", "quantity is 12.5");
        let r2 = store.apply_holding_trade(&trade).unwrap();
        assert!(!r2.applied, "duplicate trade key ignored");
        assert_eq!(r2.holding.quantity, "12.5", "quantity not doubled");
    }

    #[test]
    fn file_permissions_and_vacuum_into_restore() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("ledger.db");
        let store = Store::open(&db_path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&db_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "SQLite file mode must be 0600");
        }
        store
            .create_account(&NewAccount {
                name: "Backup Bank".to_owned(),
                kind: AccountKind::Bank,
                institution: None,
                anchored_balance_yen: 42_000,
                anchored_at: None,
                funding_cutoff_days_before: 0,
                funding_cutoff_time: "23:59".to_owned(),
                retry_cutoff_time: None,
            })
            .unwrap();

        let backup_path = dir.path().join("backup.db");
        store.vacuum_into(&backup_path).unwrap();
        let restored = Store::open(&backup_path).unwrap();
        let accounts = restored.list_accounts().unwrap();
        assert_eq!(accounts.len(), 1, "restored backup contains account");
        assert_eq!(accounts[0].name, "Backup Bank", "restored account name");
        assert_eq!(accounts[0].computed_balance_yen, 42_000, "restored balance");
    }
}
