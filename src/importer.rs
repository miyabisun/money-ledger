//! Pure statement parsing (Moneytree CSV/XLSX and `MoneyForward` 10-column CSV),
//! account mapping resolution, deterministic deduplication, tentative transaction
//! reconciliation, inter-account transfer & bill settlement detection, and balance
//! consistency reporting.

use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
};

use calamine::{Data, Reader, Xlsx};
use serde::Serialize;

use crate::{
    analytics::compute_account_balance,
    calendar::Date,
    domain::{
        Account, AccountKind, AccountMapping, Bill, BillStatus, BillingRule, CategoryRule,
        ImportProvider, Transaction, TransactionKind, TransactionStatus, match_category,
    },
};

const MAX_STRICT_DATE_DIFF_DAYS: i64 = 7;
const MAX_FUZZY_DATE_DIFF_DAYS: i64 = 5;
const MAX_FUZZY_AMOUNT_DIFF_YEN: i64 = 500;
const MAX_FUZZY_AMOUNT_DIFF_PERCENT: i64 = 5;
const MAX_TRANSFER_PAIR_DAYS: i64 = 3;
const MAX_BILL_SETTLEMENT_DAYS: i64 = 5;

/// Normalized statement row parsed from Moneytree or `MoneyForward`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRow {
    pub row_number: usize,
    pub occurred_on: Date,
    pub signed_amount_yen: i64,
    pub description: String,
    pub institution: String,
    pub account_name: String,
    pub external_account_key: String,
    pub category: String,
    pub memo: Option<String>,
    pub currency: String,
    pub reported_balance_yen: Option<i64>,
    pub calc_target: bool,
    pub is_transfer: bool,
    pub explicit_external_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UnmappedAccount {
    pub provider: ImportProvider,
    pub external_account_key: String,
    pub institution: String,
    pub account_name: String,
    pub row_count: usize,
    pub sample_merchant: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AccountBalanceReport {
    pub account_id: i64,
    pub account_name: String,
    pub kind: AccountKind,
    pub anchored_balance_yen: i64,
    pub anchored_at: Option<String>,
    pub computed_balance_yen: i64,
    pub delta_yen: i64,
    pub reported_balance_yen: Option<i64>,
    pub discrepancy_yen: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ImportPreviewRow {
    pub row_number: usize,
    pub occurred_on: String,
    pub account_name: String,
    pub description: String,
    pub signed_amount_yen: i64,
    pub category: String,
    pub outcome: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ImportReport {
    pub provider: ImportProvider,
    pub dry_run: bool,
    pub total_rows: usize,
    pub imported: usize,
    pub deduplicated: usize,
    pub reconciled_tentative: usize,
    pub needs_review: usize,
    pub settled_bills: usize,
    pub last_reconciled_at: Option<String>,
    pub unmapped_accounts: Vec<UnmappedAccount>,
    pub account_balances: Vec<AccountBalanceReport>,
    pub preview_rows: Vec<ImportPreviewRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateLink {
    pub candidate_transaction_id: i64,
    pub reason: String,
    pub amount_diff_yen: i64,
    pub date_diff_days: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedInsert {
    pub account_id: i64,
    pub occurred_on: String,
    pub kind: TransactionKind,
    pub transfer_peer_account_id: Option<i64>,
    pub amount_yen: i64,
    pub status: TransactionStatus,
    pub merchant: String,
    pub category: String,
    pub memo: Option<String>,
    pub source: String,
    pub external_key: String,
    pub extra_keys: Vec<String>,
    pub exclude_from_pl: bool,
    pub review_candidates: Vec<CandidateLink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedPromotion {
    pub target_transaction_id: i64,
    pub occurred_on: String,
    pub merchant: String,
    pub category: Option<String>,
    pub external_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportAction {
    Insert(PlannedInsert),
    PromoteTentative(PlannedPromotion),
    SettleBill { bill_id: i64 },
}

#[derive(Debug, Clone)]
pub struct ImportPlan {
    pub actions: Vec<ImportAction>,
    pub report: ImportReport,
}

pub struct ReconcileContext<'a> {
    pub accounts: &'a [Account],
    pub billing_rules: &'a [BillingRule],
    pub bills: &'a [Bill],
    pub existing_transactions: &'a [Transaction],
    pub existing_external_keys: &'a HashSet<String>,
    pub category_rules: &'a [CategoryRule],
    pub account_mappings: &'a [AccountMapping],
}

/// Decodes raw bytes from UTF-8 (with or without BOM) or `Shift_JIS` / CP932.
///
/// # Errors
/// Returns an error if the input is empty or cannot be decoded cleanly.
pub fn decode_text_bytes(bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("uploaded file is empty".to_owned());
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest)
            .map(str::to_owned)
            .map_err(|_| "file starts with UTF-8 BOM but contains invalid UTF-8".to_owned());
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok(s.to_owned());
    }
    let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(bytes);
    if had_errors {
        return Err("unsupported text encoding (expected UTF-8 or Shift_JIS/CP932)".to_owned());
    }
    Ok(decoded.into_owned())
}

/// Returns true if bytes start with a ZIP header (`PK\x03\x04`) or filename has `.xlsx` extension.
#[must_use]
pub fn is_xlsx_input(bytes: &[u8], filename: Option<&str>) -> bool {
    let by_ext = filename.is_some_and(|name| name.trim().to_ascii_lowercase().ends_with(".xlsx"));
    let by_magic = bytes.len() >= 4 && &bytes[0..4] == b"PK\x03\x04";
    by_ext || by_magic
}

/// Parses a Moneytree CSV or `.xlsx` file into normalized statement rows.
///
/// # Errors
/// Returns an error if the file is corrupted, missing required columns, or contains invalid rows.
pub fn parse_moneytree(bytes: &[u8], filename: Option<&str>) -> Result<Vec<ParsedRow>, String> {
    if bytes.is_empty() {
        return Err("uploaded file is empty".to_owned());
    }
    let grid = if is_xlsx_input(bytes, filename) {
        parse_xlsx_grid(bytes)?
    } else {
        let text = decode_text_bytes(bytes)?;
        parse_csv_grid(&text)?
    };
    parse_moneytree_grid(&grid)
}

/// Parses a `MoneyForward` standard 10-column CSV file (UTF-8 / BOM / CP932).
///
/// # Errors
/// Returns an error if headers are missing/invalid or any row is malformed.
pub fn parse_moneyforward(bytes: &[u8]) -> Result<Vec<ParsedRow>, String> {
    let text = decode_text_bytes(bytes)?;
    let grid = parse_csv_grid(&text)?;
    parse_moneyforward_grid(&grid)
}

fn parse_csv_grid(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for (idx, record) in reader.records().enumerate() {
        let rec = record.map_err(|e| format!("CSV parse error at line {}: {e}", idx + 1))?;
        let cells: Vec<String> = rec.iter().map(|c| c.trim().to_owned()).collect();
        if cells.iter().all(String::is_empty) {
            continue;
        }
        rows.push(cells);
    }
    if rows.is_empty() {
        return Err("CSV file contains no rows".to_owned());
    }
    Ok(rows)
}

fn parse_xlsx_grid(bytes: &[u8]) -> Result<Vec<Vec<String>>, String> {
    let cursor = Cursor::new(bytes);
    let mut workbook = Xlsx::new(cursor).map_err(|e| format!("invalid XLSX file: {e}"))?;
    let sheet_name = workbook
        .sheet_names()
        .first()
        .cloned()
        .ok_or_else(|| "XLSX workbook contains no worksheets".to_owned())?;
    let range = workbook
        .worksheet_range(&sheet_name)
        .map_err(|e| format!("failed to read XLSX sheet '{sheet_name}': {e}"))?;

    let mut rows = Vec::new();
    for row in range.rows() {
        let cells: Vec<String> = row.iter().map(cell_to_string).collect();
        if cells.iter().all(String::is_empty) {
            continue;
        }
        rows.push(cells);
    }
    if rows.is_empty() {
        return Err("XLSX sheet contains no rows".to_owned());
    }
    Ok(rows)
}

fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => s.trim().to_owned(),
        Data::Int(v) => v.to_string(),
        Data::Float(v) => {
            if (v.fract()).abs() < f64::EPSILON {
                format!("{v:.0}")
            } else {
                v.to_string()
            }
        }
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => excel_serial_to_date(dt.as_f64())
            .map_or_else(|| dt.as_f64().to_string(), |d| d.to_string()),
        Data::Error(e) => format!("{e:?}"),
    }
}

/// Converts an Excel serial date number (1900 date system) to a `Date`.
#[allow(clippy::cast_possible_truncation)]
fn excel_serial_to_date(serial: f64) -> Option<Date> {
    if !serial.is_finite() || !(1.0..=100_000.0).contains(&serial) {
        return None;
    }
    // Excel epoch: 1899-12-30 (accounts for Lotus 1-2-3 1900-02-29 bug).
    let epoch = Date::new(1899, 12, 30).ok()?;
    let days = serial.floor() as i64;
    Some(epoch.add_days(days))
}

fn normalize_header(raw: &str) -> String {
    raw.trim()
        .replace('\u{FEFF}', "")
        .replace('（', "(")
        .replace('）', ")")
        .replace('　', " ")
        .to_lowercase()
}

struct MoneytreeColumns {
    date: usize,
    amount: usize,
    description: Option<usize>,
    institution: Option<usize>,
    account: Option<usize>,
    category: Option<usize>,
    memo: Option<usize>,
    tags: Option<usize>,
    currency: Option<usize>,
    balance: Option<usize>,
}

fn detect_moneytree_columns(header: &[String]) -> Option<MoneytreeColumns> {
    let mut date = None;
    let mut amount = None;
    let mut description = None;
    let mut institution = None;
    let mut account = None;
    let mut category = None;
    let mut memo = None;
    let mut tags = None;
    let mut currency = None;
    let mut balance = None;

    for (idx, cell) in header.iter().enumerate() {
        let h = normalize_header(cell);
        match h.as_str() {
            "日付" | "取引日" | "利用日" | "date" | "transaction date" => {
                date.get_or_insert(idx);
            }
            "金額" | "金額(円)" | "amount" => {
                amount.get_or_insert(idx);
            }
            "内容" | "取引の内容" | "摘要" | "説明" | "description" | "merchant" | "payee" =>
            {
                description.get_or_insert(idx);
            }
            "金融機関" | "保有金融機関" | "機関" | "institution" | "bank" => {
                institution.get_or_insert(idx);
            }
            "口座" | "口座名" | "口座番号" | "アカウント" | "account" | "account name" =>
            {
                account.get_or_insert(idx);
            }
            "カテゴリ" | "カテゴリー" | "費目" | "大項目" | "category" => {
                category.get_or_insert(idx);
            }
            "メモ" | "備考" | "memo" | "note" | "notes" => {
                memo.get_or_insert(idx);
            }
            "タグ" | "tag" | "tags" => {
                tags.get_or_insert(idx);
            }
            "通貨" | "currency" => {
                currency.get_or_insert(idx);
            }
            "残高" | "口座残高" | "balance" => {
                balance.get_or_insert(idx);
            }
            _ => {}
        }
    }

    Some(MoneytreeColumns {
        date: date?,
        amount: amount?,
        description,
        institution,
        account,
        category,
        memo,
        tags,
        currency,
        balance,
    })
}

fn parse_moneytree_grid(grid: &[Vec<String>]) -> Result<Vec<ParsedRow>, String> {
    let scan_limit = grid.len().min(10);
    let mut header_match = None;
    for (idx, row) in grid.iter().take(scan_limit).enumerate() {
        if let Some(cols) = detect_moneytree_columns(row) {
            header_match = Some((idx, cols));
            break;
        }
    }
    let (header_idx, cols) = header_match.ok_or_else(|| {
        "Moneytree header row not found (expected at least 日付/取引日 and 金額 columns)".to_owned()
    })?;

    let mut parsed = Vec::new();
    for (offset, row) in grid.iter().skip(header_idx + 1).enumerate() {
        let row_number = header_idx + offset + 2;
        let raw_date = cell_at(row, cols.date);
        let raw_amount = cell_at(row, cols.amount);
        if raw_date.is_empty() && raw_amount.is_empty() {
            continue;
        }
        let occurred_on = parse_flexible_date(raw_date)
            .map_err(|e| format!("row {row_number}: invalid date '{raw_date}': {e}"))?;
        let signed_amount_yen = parse_signed_yen(raw_amount)
            .map_err(|e| format!("row {row_number}: invalid amount '{raw_amount}': {e}"))?;
        if signed_amount_yen == 0 {
            continue;
        }
        let description = cols
            .description
            .map_or("", |i| cell_at(row, i))
            .trim()
            .to_owned();
        let institution = cols
            .institution
            .map_or("", |i| cell_at(row, i))
            .trim()
            .to_owned();
        let account_name = cols
            .account
            .map_or("", |i| cell_at(row, i))
            .trim()
            .to_owned();
        let external_account_key = build_external_account_key(&institution, &account_name);
        let category = cols
            .category
            .map_or("", |i| cell_at(row, i))
            .trim()
            .to_owned();
        let raw_memo = cols.memo.map_or("", |i| cell_at(row, i)).trim();
        let raw_tags = cols.tags.map_or("", |i| cell_at(row, i)).trim();
        let memo = combine_memo_and_tags(raw_memo, raw_tags);
        let currency = {
            let c = cols
                .currency
                .map_or("", |i| cell_at(row, i))
                .trim()
                .to_uppercase();
            if c.is_empty() { "JPY".to_owned() } else { c }
        };
        let reported_balance_yen = match cols.balance.map(|i| cell_at(row, i)) {
            Some(b) if !b.is_empty() => Some(
                parse_signed_yen(b)
                    .map_err(|e| format!("row {row_number}: invalid balance '{b}': {e}"))?,
            ),
            _ => None,
        };

        parsed.push(ParsedRow {
            row_number,
            occurred_on,
            signed_amount_yen,
            description,
            institution,
            account_name,
            external_account_key,
            category,
            memo,
            currency,
            reported_balance_yen,
            calc_target: true,
            is_transfer: false,
            explicit_external_key: None,
        });
    }
    if parsed.is_empty() {
        return Err("no transaction rows found in Moneytree file".to_owned());
    }
    Ok(parsed)
}

struct MoneyforwardColumns {
    calc: usize,
    date: usize,
    desc: usize,
    amount: usize,
    inst: usize,
    major_cat: Option<usize>,
    minor_cat: Option<usize>,
    memo: Option<usize>,
    transfer: usize,
    id: usize,
}

fn detect_moneyforward_columns(header: &[String]) -> Result<MoneyforwardColumns, String> {
    let mut calc_col = None;
    let mut date_col = None;
    let mut desc_col = None;
    let mut amount_col = None;
    let mut inst_col = None;
    let mut major_cat = None;
    let mut minor_cat = None;
    let mut memo = None;
    let mut transfer_col = None;
    let mut id_col = None;

    for (idx, cell) in header.iter().enumerate() {
        match normalize_header(cell).as_str() {
            "計算対象" => calc_col = Some(idx),
            "日付" => date_col = Some(idx),
            "内容" => desc_col = Some(idx),
            "金額(円)" | "金額" => amount_col = Some(idx),
            "保有金融機関" => inst_col = Some(idx),
            "大項目" => major_cat = Some(idx),
            "中項目" => minor_cat = Some(idx),
            "メモ" => memo = Some(idx),
            "振替" => transfer_col = Some(idx),
            "id" => id_col = Some(idx),
            _ => {}
        }
    }

    let (Some(calc), Some(date), Some(desc), Some(amount), Some(inst), Some(transfer), Some(id)) = (
        calc_col,
        date_col,
        desc_col,
        amount_col,
        inst_col,
        transfer_col,
        id_col,
    ) else {
        return Err(
            "MoneyForward CSV must include standard 10 columns (計算対象, 日付, 内容, 金額（円）, 保有金融機関, 大項目, 中項目, メモ, 振替, ID)".to_owned(),
        );
    };

    Ok(MoneyforwardColumns {
        calc,
        date,
        desc,
        amount,
        inst,
        major_cat,
        minor_cat,
        memo,
        transfer,
        id,
    })
}

fn parse_moneyforward_grid(grid: &[Vec<String>]) -> Result<Vec<ParsedRow>, String> {
    let header = grid
        .first()
        .ok_or_else(|| "MoneyForward CSV has no header row".to_owned())?;
    let cols = detect_moneyforward_columns(header)?;

    let mut parsed = Vec::new();
    for (offset, row) in grid.iter().skip(1).enumerate() {
        let row_number = offset + 2;
        if row.iter().all(String::is_empty) {
            continue;
        }
        let raw_date = cell_at(row, cols.date);
        let raw_amount = cell_at(row, cols.amount);
        let raw_id = cell_at(row, cols.id).trim();
        if raw_id.is_empty() {
            return Err(format!("row {row_number}: missing MoneyForward ID"));
        }
        let calc_target = parse_bool_flag(cell_at(row, cols.calc))
            .map_err(|e| format!("row {row_number}: invalid 計算対象: {e}"))?;
        let is_transfer = parse_bool_flag(cell_at(row, cols.transfer))
            .map_err(|e| format!("row {row_number}: invalid 振替: {e}"))?;
        let occurred_on = parse_flexible_date(raw_date)
            .map_err(|e| format!("row {row_number}: invalid date '{raw_date}': {e}"))?;
        let signed_amount_yen = parse_signed_yen(raw_amount)
            .map_err(|e| format!("row {row_number}: invalid amount '{raw_amount}': {e}"))?;
        if signed_amount_yen == 0 {
            continue;
        }
        let description = cell_at(row, cols.desc).trim().to_owned();
        let institution = cell_at(row, cols.inst).trim().to_owned();
        let external_account_key = if institution.is_empty() {
            "未指定口座".to_owned()
        } else {
            institution.clone()
        };
        let major = cols.major_cat.map_or("", |i| cell_at(row, i)).trim();
        let minor = cols.minor_cat.map_or("", |i| cell_at(row, i)).trim();
        let category = combine_mf_category(major, minor);
        let memo = cols
            .memo
            .map(|i| cell_at(row, i).trim().to_owned())
            .filter(|m| !m.is_empty());

        parsed.push(ParsedRow {
            row_number,
            occurred_on,
            signed_amount_yen,
            description,
            institution: institution.clone(),
            account_name: institution,
            external_account_key,
            category,
            memo,
            currency: "JPY".to_owned(),
            reported_balance_yen: None,
            calc_target,
            is_transfer,
            explicit_external_key: Some(format!("moneyforward:{raw_id}")),
        });
    }
    if parsed.is_empty() {
        return Err("no transaction rows found in MoneyForward CSV".to_owned());
    }
    Ok(parsed)
}

fn cell_at(row: &[String], idx: usize) -> &str {
    row.get(idx).map_or("", String::as_str)
}

fn parse_bool_flag(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Ok(true),
        "0" | "false" | "no" | "" => Ok(false),
        other => Err(format!("expected 0 or 1, got '{other}'")),
    }
}

fn combine_mf_category(major: &str, minor: &str) -> String {
    match (major.is_empty(), minor.is_empty()) {
        (true, true) => "未分類".to_owned(),
        (false, true) => major.to_owned(),
        (true, false) => minor.to_owned(),
        (false, false) => {
            if minor == "未分類" || minor == major {
                major.to_owned()
            } else {
                format!("{major}/{minor}")
            }
        }
    }
}

fn combine_memo_and_tags(memo: &str, tags: &str) -> Option<String> {
    match (memo.is_empty(), tags.is_empty()) {
        (true, true) => None,
        (false, true) => Some(memo.to_owned()),
        (true, false) => Some(format!("[{tags}]")),
        (false, false) => Some(format!("{memo} [{tags}]")),
    }
}

fn build_external_account_key(institution: &str, account_name: &str) -> String {
    match (institution.is_empty(), account_name.is_empty()) {
        (true, true) => "未指定口座".to_owned(),
        (false, true) => institution.to_owned(),
        (true, false) => account_name.to_owned(),
        (false, false) => {
            if normalize_name(account_name).contains(&normalize_name(institution)) {
                account_name.to_owned()
            } else {
                format!("{institution} / {account_name}")
            }
        }
    }
}

/// Parses `YYYY-MM-DD`, `YYYY/MM/DD`, `YYYY/M/D`, optional trailing time/weekday, or Excel serial number.
fn parse_flexible_date(raw: &str) -> Result<Date, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty date".to_owned());
    }
    // Strip trailing weekday or timestamp (e.g. "2026/12/05 (土)" or "2026-12-05T10:00:00").
    let date_part = trimmed
        .split([' ', 'T', '(', '（'])
        .next()
        .unwrap_or(trimmed);

    if let Ok(d) = Date::parse(date_part) {
        return Ok(d);
    }

    let normalized = date_part.replace(['/', '.'], "-");
    let parts: Vec<&str> = normalized.split('-').collect();
    if parts.len() == 3 {
        let year: i32 = parts[0]
            .parse()
            .map_err(|_| format!("invalid year in '{trimmed}'"))?;
        let month: u32 = parts[1]
            .parse()
            .map_err(|_| format!("invalid month in '{trimmed}'"))?;
        let day: u32 = parts[2]
            .parse()
            .map_err(|_| format!("invalid day in '{trimmed}'"))?;
        return Date::new(year, month, day);
    }

    if let Ok(serial) = trimmed.parse::<f64>()
        && let Some(date) = excel_serial_to_date(serial)
    {
        return Ok(date);
    }

    Err(format!("unrecognized date format '{trimmed}'"))
}

/// Parses a signed integer yen amount (tolerates commas, currency symbols, full-width minus, and `.00`).
#[allow(clippy::cast_possible_truncation)]
fn parse_signed_yen(raw: &str) -> Result<i64, String> {
    let cleaned: String = raw
        .trim()
        .replace(['¥', '￥', ',', ' ', '\u{3000}'], "")
        .replace(['−', 'ー', '‐'], "-");
    if cleaned.is_empty() {
        return Err("empty amount".to_owned());
    }
    if let Ok(v) = cleaned.parse::<i64>() {
        return Ok(v);
    }
    if let Ok(f) = cleaned.parse::<f64>()
        && f.is_finite()
    {
        return Ok(f.round() as i64);
    }
    Err(format!("cannot parse '{raw}' as yen amount"))
}

fn normalize_name(s: &str) -> String {
    s.trim()
        .replace('　', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Deterministic 64-bit FNV-1a hash for stable cross-platform external keys.
fn fnv1a_64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Resolves an external account key to a ledger `account_id` using explicit mappings first,
/// then deterministic name/institution matching.
#[must_use]
pub fn resolve_account_id(
    provider: ImportProvider,
    ext_key: &str,
    institution: &str,
    account_name: &str,
    mappings: &[AccountMapping],
    accounts: &[Account],
) -> Option<i64> {
    let norm_key = normalize_name(ext_key);
    let norm_inst = normalize_name(institution);
    let norm_acc = normalize_name(account_name);

    // 1. Explicit mapping table match
    if let Some(m) = mappings
        .iter()
        .find(|m| m.provider == provider && normalize_name(&m.external_account_key) == norm_key)
    {
        return Some(m.account_id);
    }

    // 2. Exact account name match
    if let Some(a) = accounts.iter().find(|a| {
        let n = normalize_name(&a.name);
        n == norm_key || (!norm_acc.is_empty() && n == norm_acc)
    }) {
        return Some(a.id);
    }

    // 3. Combined institution + account name match
    if !norm_inst.is_empty()
        && !norm_acc.is_empty()
        && let Some(a) = accounts.iter().find(|a| {
            let a_inst = a
                .institution
                .as_deref()
                .map(normalize_name)
                .unwrap_or_default();
            let a_name = normalize_name(&a.name);
            a_inst == norm_inst && (a_name == norm_acc || a_name.contains(&norm_acc))
        })
    {
        return Some(a.id);
    }

    // 4. Unique institution match
    let inst_candidates: Vec<i64> = accounts
        .iter()
        .filter(|a| {
            a.institution.as_deref().is_some_and(|i| {
                let ni = normalize_name(i);
                !ni.is_empty() && (ni == norm_key || (!norm_inst.is_empty() && ni == norm_inst))
            })
        })
        .map(|a| a.id)
        .collect();
    if inst_candidates.len() == 1 {
        return Some(inst_candidates[0]);
    }

    None
}

/// Returns true if a tentative merchant description is a generic placeholder.
#[must_use]
pub fn is_placeholder_merchant(merchant: &str) -> bool {
    let n = normalize_name(merchant);
    n.is_empty()
        || matches!(
            n.as_str(),
            "visa加盟店"
                | "mastercard加盟店"
                | "jcb加盟店"
                | "カード利用"
                | "クレジットカード利用"
                | "加盟店"
                | "不明"
                | "unknown"
        )
        || n.starts_with("visa加盟店")
}

/// Checks whether an amount difference falls within `±500 yen` or `±5%` of the statement amount.
#[must_use]
pub fn is_fuzzy_amount_match(imported_abs: i64, tentative_abs: i64) -> bool {
    let diff = (imported_abs - tentative_abs).abs();
    diff <= MAX_FUZZY_AMOUNT_DIFF_YEN
        || diff.saturating_mul(100) <= imported_abs.saturating_mul(MAX_FUZZY_AMOUNT_DIFF_PERCENT)
}

fn looks_like_transfer_description(desc: &str, peer: &Account) -> bool {
    let n = normalize_name(desc);
    let keywords = [
        "振替",
        "振込",
        "入金",
        "出金",
        "移管",
        "チャージ",
        "transfer",
    ];
    if keywords.iter().any(|k| n.contains(k)) {
        return true;
    }
    let peer_name = normalize_name(&peer.name);
    if !peer_name.is_empty() && n.contains(&peer_name) {
        return true;
    }
    if let Some(ref inst) = peer.institution {
        let peer_inst = normalize_name(inst);
        if !peer_inst.is_empty() && n.contains(&peer_inst) {
            return true;
        }
    }
    false
}

struct MappedRow {
    row: ParsedRow,
    account_id: i64,
    external_key: String,
}

/// Plans all database mutations and builds the reconciliation report as a pure function.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn plan_import(
    provider: ImportProvider,
    dry_run: bool,
    raw_rows: &[ParsedRow],
    ctx: &ReconcileContext<'_>,
) -> ImportPlan {
    let accounts_by_id: HashMap<i64, &Account> = ctx.accounts.iter().map(|a| (a.id, a)).collect();
    let rules_by_id: HashMap<i64, &BillingRule> =
        ctx.billing_rules.iter().map(|r| (r.id, r)).collect();

    // 1. Resolve accounts & collect unmapped accounts
    let mut unmapped_map: HashMap<String, UnmappedAccount> = HashMap::new();
    let mut mapped_pre_key: Vec<(ParsedRow, i64)> = Vec::new();
    let mut latest_reported_balance: HashMap<i64, (Date, i64)> = HashMap::new();

    for row in raw_rows {
        if let Some(account_id) = resolve_account_id(
            provider,
            &row.external_account_key,
            &row.institution,
            &row.account_name,
            ctx.account_mappings,
            ctx.accounts,
        ) {
            if let Some(bal) = row.reported_balance_yen {
                latest_reported_balance
                    .entry(account_id)
                    .and_modify(|(d, v)| {
                        if row.occurred_on >= *d {
                            *d = row.occurred_on;
                            *v = bal;
                        }
                    })
                    .or_insert((row.occurred_on, bal));
            }
            mapped_pre_key.push((row.clone(), account_id));
        } else {
            unmapped_map
                .entry(row.external_account_key.clone())
                .and_modify(|u| u.row_count += 1)
                .or_insert_with(|| UnmappedAccount {
                    provider,
                    external_account_key: row.external_account_key.clone(),
                    institution: row.institution.clone(),
                    account_name: row.account_name.clone(),
                    row_count: 1,
                    sample_merchant: row.description.clone(),
                });
        }
    }

    let mut unmapped_accounts: Vec<UnmappedAccount> = unmapped_map.into_values().collect();
    unmapped_accounts.sort_by(|a, b| a.external_account_key.cmp(&b.external_account_key));

    // 2. Assign deterministic external keys & deduplicate
    let mut occurrence_counts: HashMap<(i64, Date, i64, String), usize> = HashMap::new();
    let mut active_rows: Vec<MappedRow> = Vec::new();
    let mut preview_rows: Vec<ImportPreviewRow> = Vec::new();
    let mut deduplicated = 0usize;

    for (row, account_id) in mapped_pre_key {
        let external_key = if let Some(ref explicit) = row.explicit_external_key {
            explicit.clone()
        } else {
            let norm_desc = normalize_name(&row.description);
            let group_key = (
                account_id,
                row.occurred_on,
                row.signed_amount_yen,
                norm_desc.clone(),
            );
            let count = occurrence_counts.entry(group_key).or_insert(0);
            *count += 1;
            let hash = fnv1a_64(&norm_desc);
            format!(
                "moneytree:{account_id}:{}:{}:{hash:016x}:{count}",
                row.occurred_on, row.signed_amount_yen
            )
        };

        if ctx.existing_external_keys.contains(&external_key) {
            deduplicated += 1;
            preview_rows.push(ImportPreviewRow {
                row_number: row.row_number,
                occurred_on: row.occurred_on.to_string(),
                account_name: accounts_by_id
                    .get(&account_id)
                    .map_or_else(|| format!("#{account_id}"), |a| a.name.clone()),
                description: row.description,
                signed_amount_yen: row.signed_amount_yen,
                category: row.category,
                outcome: "deduplicated".to_owned(),
                note: Some("取り込み済みのためスキップ".to_owned()),
            });
            continue;
        }

        active_rows.push(MappedRow {
            row,
            account_id,
            external_key,
        });
    }

    // 3. Detect inter-account transfer pairs within the batch
    let mut paired_indices: HashSet<usize> = HashSet::new();
    let mut transfer_pairs: Vec<(usize, usize)> = Vec::new();
    for i in 0..active_rows.len() {
        if paired_indices.contains(&i) || active_rows[i].row.signed_amount_yen >= 0 {
            continue;
        }
        let out_row = &active_rows[i];
        let Some(out_acc) = accounts_by_id.get(&out_row.account_id) else {
            continue;
        };
        if out_acc.kind == AccountKind::CreditCard {
            continue;
        }
        for (j, in_row) in active_rows.iter().enumerate() {
            if i == j || paired_indices.contains(&j) {
                continue;
            }
            if in_row.account_id == out_row.account_id
                || in_row.row.signed_amount_yen != -out_row.row.signed_amount_yen
            {
                continue;
            }
            let day_diff =
                (out_row.row.occurred_on.to_days() - in_row.row.occurred_on.to_days()).abs();
            if day_diff > MAX_TRANSFER_PAIR_DAYS {
                continue;
            }
            let Some(in_acc) = accounts_by_id.get(&in_row.account_id) else {
                continue;
            };
            if in_acc.kind == AccountKind::CreditCard {
                continue;
            }
            let flagged = (out_row.row.is_transfer && in_row.row.is_transfer)
                || looks_like_transfer_description(&out_row.row.description, in_acc)
                || looks_like_transfer_description(&in_row.row.description, out_acc);
            if flagged {
                paired_indices.insert(i);
                paired_indices.insert(j);
                transfer_pairs.push((i, j));
                break;
            }
        }
    }

    let mut actions: Vec<ImportAction> = Vec::new();
    let mut imported = 0usize;
    let mut reconciled_tentative = 0usize;
    let mut needs_review = 0usize;
    let mut settled_bills = 0usize;
    let mut settled_bill_ids: HashSet<i64> = HashSet::new();
    let mut claimed_tentative_ids: HashSet<i64> = HashSet::new();

    // Emit paired transfers
    for (out_idx, in_idx) in transfer_pairs {
        let out_row = &active_rows[out_idx];
        let in_row = &active_rows[in_idx];
        let out_name = accounts_by_id
            .get(&out_row.account_id)
            .map_or_else(|| format!("#{}", out_row.account_id), |a| a.name.clone());
        let in_name = accounts_by_id
            .get(&in_row.account_id)
            .map_or_else(|| format!("#{}", in_row.account_id), |a| a.name.clone());

        actions.push(ImportAction::Insert(PlannedInsert {
            account_id: out_row.account_id,
            occurred_on: out_row.row.occurred_on.to_string(),
            kind: TransactionKind::Transfer,
            transfer_peer_account_id: Some(in_row.account_id),
            amount_yen: out_row.row.signed_amount_yen.abs(),
            status: TransactionStatus::Confirmed,
            merchant: if out_row.row.description.is_empty() {
                format!("{out_name} → {in_name}")
            } else {
                out_row.row.description.clone()
            },
            category: "振替".to_owned(),
            memo: out_row.row.memo.clone(),
            source: provider.as_str().to_owned(),
            external_key: out_row.external_key.clone(),
            extra_keys: vec![in_row.external_key.clone()],
            exclude_from_pl: false,
            review_candidates: Vec::new(),
        }));
        imported += 1;
        preview_rows.push(ImportPreviewRow {
            row_number: out_row.row.row_number,
            occurred_on: out_row.row.occurred_on.to_string(),
            account_name: format!("{out_name} → {in_name}"),
            description: out_row.row.description.clone(),
            signed_amount_yen: out_row.row.signed_amount_yen,
            category: "振替".to_owned(),
            outcome: "transfer".to_owned(),
            note: Some(format!(
                "口座間振替として統合（対向行 #{}）",
                in_row.row.row_number
            )),
        });
    }

    // 4. Process remaining rows: bill settlement, tentative reconciliation, or normal insert
    for (idx, item) in active_rows.iter().enumerate() {
        if paired_indices.contains(&idx) {
            continue;
        }
        let acc = accounts_by_id.get(&item.account_id).copied();
        let acc_name = acc.map_or_else(|| format!("#{}", item.account_id), |a| a.name.clone());
        let abs_amount = item.row.signed_amount_yen.abs();
        let is_outflow = item.row.signed_amount_yen < 0;

        // 4a. Check bank auto-debit bill settlement (credit card withdrawal, etc.)
        if is_outflow
            && acc.is_some_and(|a| a.kind == AccountKind::Bank)
            && let Some(matched_bill) =
                find_matching_scheduled_bill(item, ctx.bills, &rules_by_id, &settled_bill_ids)
        {
            settled_bill_ids.insert(matched_bill.id);
            settled_bills += 1;
            let peer_card_id = matched_bill
                .billing_rule_id
                .and_then(|rid| rules_by_id.get(&rid))
                .and_then(|r| r.card_account_id);
            actions.push(ImportAction::SettleBill {
                bill_id: matched_bill.id,
            });
            actions.push(ImportAction::Insert(PlannedInsert {
                account_id: item.account_id,
                occurred_on: item.row.occurred_on.to_string(),
                kind: TransactionKind::Transfer,
                transfer_peer_account_id: peer_card_id,
                amount_yen: abs_amount,
                status: TransactionStatus::Confirmed,
                merchant: if item.row.description.is_empty() {
                    matched_bill.title.clone()
                } else {
                    item.row.description.clone()
                },
                category: "振替".to_owned(),
                memo: item.row.memo.clone(),
                source: provider.as_str().to_owned(),
                external_key: item.external_key.clone(),
                extra_keys: Vec::new(),
                exclude_from_pl: false,
                review_candidates: Vec::new(),
            }));
            imported += 1;
            preview_rows.push(ImportPreviewRow {
                row_number: item.row.row_number,
                occurred_on: item.row.occurred_on.to_string(),
                account_name: acc_name,
                description: item.row.description.clone(),
                signed_amount_yen: item.row.signed_amount_yen,
                category: "振替".to_owned(),
                outcome: "settled_bill".to_owned(),
                note: Some(format!("請求「{}」を引落完了へ消込", matched_bill.title)),
            });
            continue;
        }

        // 4b. Determine base kind & exclude_from_pl
        let (kind, exclude_from_pl) = if item.row.is_transfer {
            if is_outflow {
                (TransactionKind::Transfer, false)
            } else {
                // Unpaired transfer inflow: keep positive balance effect while excluding from PL.
                (TransactionKind::Income, true)
            }
        } else if is_outflow {
            (TransactionKind::Expense, !item.row.calc_target)
        } else {
            (TransactionKind::Income, !item.row.calc_target)
        };

        let resolved_category = resolve_category(&item.row, ctx.category_rules);

        // 4c. Tentative reconciliation (for non-transfer expense/income rows)
        if kind != TransactionKind::Transfer {
            let mut exact_matches: Vec<&Transaction> = Vec::new();
            let mut fuzzy_matches: Vec<(&Transaction, i64, i64)> = Vec::new();

            for tx in ctx.existing_transactions {
                if tx.status != TransactionStatus::Tentative
                    || tx.account_id != item.account_id
                    || tx.kind != kind
                    || claimed_tentative_ids.contains(&tx.id)
                {
                    continue;
                }
                let Ok(tx_date) = Date::parse(&tx.occurred_on) else {
                    continue;
                };
                let date_diff = item.row.occurred_on.to_days() - tx_date.to_days();
                if tx.amount_yen == abs_amount && date_diff.abs() <= MAX_STRICT_DATE_DIFF_DAYS {
                    exact_matches.push(tx);
                } else if date_diff.abs() <= MAX_FUZZY_DATE_DIFF_DAYS
                    && is_fuzzy_amount_match(abs_amount, tx.amount_yen)
                {
                    fuzzy_matches.push((tx, abs_amount - tx.amount_yen, date_diff));
                }
            }

            if exact_matches.len() == 1 {
                let target = exact_matches[0];
                claimed_tentative_ids.insert(target.id);
                let new_merchant = if !item.row.description.is_empty()
                    && (is_placeholder_merchant(&target.merchant)
                        || target.merchant != item.row.description)
                {
                    item.row.description.clone()
                } else {
                    target.merchant.clone()
                };
                let new_category = if (target.category.trim().is_empty()
                    || target.category == "未分類")
                    && resolved_category != "未分類"
                {
                    Some(resolved_category.clone())
                } else {
                    None
                };

                actions.push(ImportAction::PromoteTentative(PlannedPromotion {
                    target_transaction_id: target.id,
                    occurred_on: item.row.occurred_on.to_string(),
                    merchant: new_merchant.clone(),
                    category: new_category,
                    external_key: item.external_key.clone(),
                }));
                reconciled_tentative += 1;
                preview_rows.push(ImportPreviewRow {
                    row_number: item.row.row_number,
                    occurred_on: item.row.occurred_on.to_string(),
                    account_name: acc_name,
                    description: new_merchant,
                    signed_amount_yen: item.row.signed_amount_yen,
                    category: resolved_category,
                    outcome: "reconciled_tentative".to_owned(),
                    note: Some(format!(
                        "仮仕訳 #{}（{}）を確定昇格",
                        target.id, target.merchant
                    )),
                });
                continue;
            }

            if exact_matches.len() >= 2 {
                let candidates: Vec<CandidateLink> = exact_matches
                    .iter()
                    .map(|tx| {
                        let tx_date = Date::parse(&tx.occurred_on).unwrap_or(item.row.occurred_on);
                        CandidateLink {
                            candidate_transaction_id: tx.id,
                            reason: "multiple_exact_matches".to_owned(),
                            amount_diff_yen: 0,
                            date_diff_days: item.row.occurred_on.to_days() - tx_date.to_days(),
                        }
                    })
                    .collect();
                actions.push(ImportAction::Insert(PlannedInsert {
                    account_id: item.account_id,
                    occurred_on: item.row.occurred_on.to_string(),
                    kind,
                    transfer_peer_account_id: None,
                    amount_yen: abs_amount,
                    status: TransactionStatus::NeedsReview,
                    merchant: item.row.description.clone(),
                    category: resolved_category.clone(),
                    memo: item.row.memo.clone(),
                    source: provider.as_str().to_owned(),
                    external_key: item.external_key.clone(),
                    extra_keys: Vec::new(),
                    exclude_from_pl,
                    review_candidates: candidates,
                }));
                needs_review += 1;
                preview_rows.push(ImportPreviewRow {
                    row_number: item.row.row_number,
                    occurred_on: item.row.occurred_on.to_string(),
                    account_name: acc_name,
                    description: item.row.description.clone(),
                    signed_amount_yen: item.row.signed_amount_yen,
                    category: resolved_category,
                    outcome: "needs_review".to_owned(),
                    note: Some(format!("同額の仮仕訳候補が {} 件競合", exact_matches.len())),
                });
                continue;
            }

            if !fuzzy_matches.is_empty() {
                let candidates: Vec<CandidateLink> = fuzzy_matches
                    .iter()
                    .map(|(tx, amount_diff, date_diff)| CandidateLink {
                        candidate_transaction_id: tx.id,
                        reason: "amount_or_date_near_match".to_owned(),
                        amount_diff_yen: *amount_diff,
                        date_diff_days: *date_diff,
                    })
                    .collect();
                actions.push(ImportAction::Insert(PlannedInsert {
                    account_id: item.account_id,
                    occurred_on: item.row.occurred_on.to_string(),
                    kind,
                    transfer_peer_account_id: None,
                    amount_yen: abs_amount,
                    status: TransactionStatus::NeedsReview,
                    merchant: item.row.description.clone(),
                    category: resolved_category.clone(),
                    memo: item.row.memo.clone(),
                    source: provider.as_str().to_owned(),
                    external_key: item.external_key.clone(),
                    extra_keys: Vec::new(),
                    exclude_from_pl,
                    review_candidates: candidates,
                }));
                needs_review += 1;
                preview_rows.push(ImportPreviewRow {
                    row_number: item.row.row_number,
                    occurred_on: item.row.occurred_on.to_string(),
                    account_name: acc_name,
                    description: item.row.description.clone(),
                    signed_amount_yen: item.row.signed_amount_yen,
                    category: resolved_category,
                    outcome: "needs_review".to_owned(),
                    note: Some(format!("金額微差の仮仕訳候補が {} 件", fuzzy_matches.len())),
                });
                continue;
            }
        }

        // 4d. Regular confirmed insert
        actions.push(ImportAction::Insert(PlannedInsert {
            account_id: item.account_id,
            occurred_on: item.row.occurred_on.to_string(),
            kind,
            transfer_peer_account_id: None,
            amount_yen: abs_amount,
            status: TransactionStatus::Confirmed,
            merchant: item.row.description.clone(),
            category: resolved_category.clone(),
            memo: item.row.memo.clone(),
            source: provider.as_str().to_owned(),
            external_key: item.external_key.clone(),
            extra_keys: Vec::new(),
            exclude_from_pl,
            review_candidates: Vec::new(),
        }));
        imported += 1;
        preview_rows.push(ImportPreviewRow {
            row_number: item.row.row_number,
            occurred_on: item.row.occurred_on.to_string(),
            account_name: acc_name,
            description: item.row.description.clone(),
            signed_amount_yen: item.row.signed_amount_yen,
            category: resolved_category,
            outcome: "imported".to_owned(),
            note: if exclude_from_pl {
                Some("計算対象外（PL除外）".to_owned())
            } else {
                None
            },
        });
    }

    preview_rows.sort_by_key(|r| r.row_number);

    // 5. Simulate post-import account balances for bank (and affected) accounts
    let mut simulated_txs: Vec<Transaction> = ctx.existing_transactions.to_vec();
    let mut synthetic_id: i64 = -1;
    for action in &actions {
        match action {
            ImportAction::Insert(ins) => {
                simulated_txs.push(Transaction {
                    id: synthetic_id,
                    account_id: ins.account_id,
                    occurred_on: ins.occurred_on.clone(),
                    kind: ins.kind,
                    transfer_peer_account_id: ins.transfer_peer_account_id,
                    amount_yen: ins.amount_yen,
                    status: ins.status,
                    merchant: ins.merchant.clone(),
                    category: ins.category.clone(),
                    memo: ins.memo.clone(),
                    source: ins.source.clone(),
                    external_key: Some(ins.external_key.clone()),
                    evidence_url: None,
                    exclude_from_pl: ins.exclude_from_pl,
                    created_at: String::new(),
                    updated_at: String::new(),
                });
                synthetic_id -= 1;
            }
            ImportAction::PromoteTentative(promo) => {
                if let Some(tx) = simulated_txs
                    .iter_mut()
                    .find(|t| t.id == promo.target_transaction_id)
                {
                    tx.status = TransactionStatus::Confirmed;
                    tx.occurred_on.clone_from(&promo.occurred_on);
                    tx.merchant.clone_from(&promo.merchant);
                }
            }
            ImportAction::SettleBill { .. } => {}
        }
    }

    let account_balances: Vec<AccountBalanceReport> = ctx
        .accounts
        .iter()
        .filter(|a| a.kind == AccountKind::Bank)
        .map(|acc| {
            let before = compute_account_balance(acc, ctx.existing_transactions);
            let after = compute_account_balance(acc, &simulated_txs);
            let reported = latest_reported_balance.get(&acc.id).map(|(_, b)| *b);
            AccountBalanceReport {
                account_id: acc.id,
                account_name: acc.name.clone(),
                kind: acc.kind,
                anchored_balance_yen: acc.anchored_balance_yen,
                anchored_at: acc.anchored_at.clone(),
                computed_balance_yen: after,
                delta_yen: after - before,
                reported_balance_yen: reported,
                discrepancy_yen: reported.map(|r| r - after),
            }
        })
        .collect();

    ImportPlan {
        actions,
        report: ImportReport {
            provider,
            dry_run,
            total_rows: raw_rows.len(),
            imported,
            deduplicated,
            reconciled_tentative,
            needs_review,
            settled_bills,
            last_reconciled_at: None,
            unmapped_accounts,
            account_balances,
            preview_rows,
        },
    }
}

fn find_matching_scheduled_bill<'a>(
    item: &MappedRow,
    bills: &'a [Bill],
    rules_by_id: &HashMap<i64, &BillingRule>,
    already_settled: &HashSet<i64>,
) -> Option<&'a Bill> {
    let abs_amount = item.row.signed_amount_yen.abs();
    let desc_norm = normalize_name(&item.row.description);

    let mut candidates: Vec<(&Bill, i64, bool)> = Vec::new();
    for bill in bills {
        if bill.status != BillStatus::Scheduled || already_settled.contains(&bill.id) {
            continue;
        }
        let bill_bank = bill.withdrawal_account_id.or_else(|| {
            bill.billing_rule_id
                .and_then(|rid| rules_by_id.get(&rid))
                .map(|r| r.withdrawal_account_id)
        });
        if bill_bank != Some(item.account_id) || bill.amount_yen != abs_amount {
            continue;
        }
        let eff_diff = Date::parse(&bill.effective_date).map_or(i64::MAX, |d| {
            (item.row.occurred_on.to_days() - d.to_days()).abs()
        });
        let due_diff = Date::parse(&bill.due_date).map_or(i64::MAX, |d| {
            (item.row.occurred_on.to_days() - d.to_days()).abs()
        });
        let min_diff = eff_diff.min(due_diff);
        if min_diff > MAX_BILL_SETTLEMENT_DAYS {
            continue;
        }
        let name_hit = (!bill.issuer.is_empty()
            && desc_norm.contains(&normalize_name(&bill.issuer)))
            || (!bill.title.is_empty() && desc_norm.contains(&normalize_name(&bill.title)))
            || desc_norm.contains("カード")
            || desc_norm.contains("引落")
            || desc_norm.contains("口座振替")
            || bill
                .billing_rule_id
                .and_then(|rid| rules_by_id.get(&rid))
                .is_some_and(|r| {
                    !r.name.is_empty() && desc_norm.contains(&normalize_name(&r.name))
                });
        candidates.push((bill, min_diff, name_hit));
    }

    candidates.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    candidates.first().map(|(b, _, _)| *b)
}

fn resolve_category(row: &ParsedRow, category_rules: &[CategoryRule]) -> String {
    let trimmed = row.category.trim();
    if !trimmed.is_empty() && trimmed != "未分類" {
        return trimmed.to_owned();
    }
    match_category(&row.description, row.memo.as_deref(), category_rules)
        .unwrap_or_else(|| "未分類".to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{fmt::Write as _, io::Write};

    use super::*;
    use crate::domain::PaymentMethod;

    /// Builds a minimal valid `.xlsx` workbook in memory for testing.
    pub fn build_test_xlsx(rows: &[Vec<&str>]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("[Content_Types].xml", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#,
        )
        .unwrap();

        zip.start_file("_rels/.rels", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
        )
        .unwrap();

        zip.start_file("xl/workbook.xml", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
        )
        .unwrap();

        zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
        )
        .unwrap();

        let mut sheet_xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for (r_idx, row) in rows.iter().enumerate() {
            let _ = write!(sheet_xml, "<row r=\"{}\">", r_idx + 1);
            for (c_idx, cell) in row.iter().enumerate() {
                let col_letter = (b'A' + u8::try_from(c_idx).unwrap()) as char;
                let escaped = cell
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let _ = write!(
                    sheet_xml,
                    "<c r=\"{col_letter}{}\" t=\"inlineStr\"><is><t>{escaped}</t></is></c>",
                    r_idx + 1
                );
            }
            sheet_xml.push_str("</row>");
        }
        sheet_xml.push_str("</sheetData></worksheet>");

        zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
        zip.write_all(sheet_xml.as_bytes()).unwrap();
        zip.finish().unwrap();
        buf.into_inner()
    }

    fn sample_bank(id: i64, name: &str, inst: &str, bal: i64) -> Account {
        Account {
            id,
            name: name.to_owned(),
            kind: AccountKind::Bank,
            institution: Some(inst.to_owned()),
            anchored_balance_yen: bal,
            anchored_at: Some("2026-12-01".to_owned()),
            computed_balance_yen: bal,
            funding_cutoff_days_before: 1,
            funding_cutoff_time: "23:59".to_owned(),
            retry_cutoff_time: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn sample_card(id: i64, name: &str, inst: &str) -> Account {
        Account {
            id,
            name: name.to_owned(),
            kind: AccountKind::CreditCard,
            institution: Some(inst.to_owned()),
            anchored_balance_yen: 0,
            anchored_at: None,
            computed_balance_yen: 0,
            funding_cutoff_days_before: 0,
            funding_cutoff_time: "23:59".to_owned(),
            retry_cutoff_time: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn parses_moneytree_csv_utf8_bom_cp932_and_xlsx() {
        let csv_body = "取引日,金額,取引の内容,保有金融機関,口座名,カテゴリ,メモ,タグ,通貨\n\
                        2026/12/05,-1280,サンプルコンビニ,サンプルカード,メインカード,食費,昼食,日常,JPY\n";

        // UTF-8
        let rows_utf8 = parse_moneytree(csv_body.as_bytes(), Some("mt.csv")).unwrap();
        assert_eq!(rows_utf8.len(), 1, "utf8 row count");
        assert_eq!(rows_utf8[0].signed_amount_yen, -1280, "utf8 amount");
        assert_eq!(
            rows_utf8[0].memo.as_deref(),
            Some("昼食 [日常]"),
            "memo + tag combined"
        );

        // UTF-8 BOM
        let mut bom_bytes = vec![0xEF, 0xBB, 0xBF];
        bom_bytes.extend_from_slice(csv_body.as_bytes());
        let rows_bom = parse_moneytree(&bom_bytes, Some("mt-bom.csv")).unwrap();
        assert_eq!(rows_bom.len(), 1, "bom row count");
        assert_eq!(rows_bom[0].description, "サンプルコンビニ", "bom merchant");

        // Shift_JIS (CP932)
        let (sjis, _, had_err) = encoding_rs::SHIFT_JIS.encode(csv_body);
        assert!(!had_err, "encoded shift_jis cleanly");
        let rows_sjis = parse_moneytree(&sjis, Some("mt-sjis.csv")).unwrap();
        assert_eq!(rows_sjis.len(), 1, "sjis row count");
        assert_eq!(
            rows_sjis[0].description, "サンプルコンビニ",
            "sjis merchant"
        );

        // XLSX
        let xlsx = build_test_xlsx(&[
            vec!["日付", "金額", "内容", "金融機関", "口座", "カテゴリ"],
            vec![
                "2026-12-05",
                "-1,280",
                "サンプルコンビニ",
                "サンプルカード",
                "メインカード",
                "食費",
            ],
        ]);
        let rows_xlsx = parse_moneytree(&xlsx, Some("mt.xlsx")).unwrap();
        assert_eq!(rows_xlsx.len(), 1, "xlsx row count");
        assert_eq!(
            rows_xlsx[0].signed_amount_yen, -1280,
            "xlsx parsed comma amount"
        );
    }

    #[test]
    fn deduplication_preserves_two_same_day_same_store_same_amount_purchases() {
        let card = sample_card(2, "メインカード", "サンプルカード");
        let csv = "日付,金額,内容,金融機関,口座,カテゴリ\n\
                   2026-12-05,-540,サンプルコンビニ,サンプルカード,メインカード,食費\n\
                   2026-12-05,-540,サンプルコンビニ,サンプルカード,メインカード,食費\n";
        let rows = parse_moneytree(csv.as_bytes(), Some("mt.csv")).unwrap();
        let existing_keys = HashSet::new();
        let ctx = ReconcileContext {
            accounts: std::slice::from_ref(&card),
            billing_rules: &[],
            bills: &[],
            existing_transactions: &[],
            existing_external_keys: &existing_keys,
            category_rules: &[],
            account_mappings: &[],
        };

        let first = plan_import(ImportProvider::Moneytree, false, &rows, &ctx);
        assert_eq!(
            first.report.imported, 2,
            "both legitimate purchases imported"
        );
        assert_eq!(first.report.deduplicated, 0, "no dupes on first import");

        // Second import with keys from first import -> 0 new, 2 deduplicated
        let mut keys_after = HashSet::new();
        for action in &first.actions {
            if let ImportAction::Insert(ins) = action {
                keys_after.insert(ins.external_key.clone());
            }
        }
        assert_eq!(keys_after.len(), 2, "two distinct occurrence keys");

        let ctx2 = ReconcileContext {
            existing_external_keys: &keys_after,
            ..ctx
        };
        let second = plan_import(ImportProvider::Moneytree, false, &rows, &ctx2);
        assert_eq!(second.report.imported, 0, "re-import creates 0 rows");
        assert_eq!(second.report.deduplicated, 2, "re-import skips both rows");
    }

    fn sample_tentative(
        id: i64,
        account_id: i64,
        date: &str,
        amount_yen: i64,
        memo: Option<&str>,
        evidence_url: Option<&str>,
    ) -> Transaction {
        Transaction {
            id,
            account_id,
            occurred_on: date.to_owned(),
            kind: TransactionKind::Expense,
            transfer_peer_account_id: None,
            amount_yen,
            status: TransactionStatus::Tentative,
            merchant: "Visa加盟店".to_owned(),
            category: "未分類".to_owned(),
            memo: memo.map(str::to_owned),
            source: "mail".to_owned(),
            external_key: Some(format!("mail:{id}")),
            evidence_url: evidence_url.map(str::to_owned),
            exclude_from_pl: false,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn reconciles_strict_fuzzy_and_ambiguous_tentative_transactions() {
        let card = sample_card(2, "メインカード", "サンプルカード");
        let existing_txs = vec![
            sample_tentative(
                10,
                2,
                "2026-12-03",
                3200,
                Some("手動メモ"),
                Some("https://shoebox.example/doc/1"),
            ),
            sample_tentative(11, 2, "2026-12-04", 10_000, None, None),
            sample_tentative(12, 2, "2026-12-05", 1500, None, None),
            sample_tentative(13, 2, "2026-12-06", 1500, None, None),
        ];

        let csv = "日付,金額,内容,金融機関,口座,カテゴリ\n\
                   2026-12-05,-3200,サンプル書店,サンプルカード,メインカード,書籍\n\
                   2026-12-06,-10320,海外オンラインストア,サンプルカード,メインカード,買物\n\
                   2026-12-07,-1500,サンプルカフェ,サンプルカード,メインカード,カフェ\n";
        let rows = parse_moneytree(csv.as_bytes(), Some("mt.csv")).unwrap();
        let keys = HashSet::new();
        let ctx = ReconcileContext {
            accounts: &[card],
            billing_rules: &[],
            bills: &[],
            existing_transactions: &existing_txs,
            existing_external_keys: &keys,
            category_rules: &[],
            account_mappings: &[],
        };

        let plan = plan_import(ImportProvider::Moneytree, false, &rows, &ctx);
        assert_eq!(
            plan.report.reconciled_tentative, 1,
            "1 strict match promoted"
        );
        assert_eq!(
            plan.report.needs_review, 2,
            "fuzzy + conflict both flagged needs_review"
        );
        assert_eq!(plan.report.imported, 0, "none inserted as plain confirmed");

        let promo = plan
            .actions
            .iter()
            .find_map(|a| match a {
                ImportAction::PromoteTentative(p) => Some(p),
                _ => None,
            })
            .unwrap();
        assert_eq!(promo.target_transaction_id, 10, "promoted tx #10");
        assert_eq!(
            promo.merchant, "サンプル書店",
            "merchant updated from placeholder"
        );
        assert_eq!(promo.category.as_deref(), Some("書籍"), "category updated");
    }

    #[test]
    fn settles_scheduled_bill_and_prevents_pl_double_count() {
        let bank = sample_bank(1, "メイン銀行", "サンプル銀行", 200_000);
        let card = sample_card(2, "メインカード", "サンプルカード");
        let rule = BillingRule {
            id: 5,
            name: "メインカード 27日引落".to_owned(),
            card_account_id: Some(2),
            withdrawal_account_id: 1,
            closing_day: 31,
            withdrawal_day: 27,
            shift_to_next_business_day: true,
            default_category: "未分類".to_owned(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        let bill = Bill {
            id: 99,
            title: "メインカード 12月請求".to_owned(),
            issuer: "サンプルカード".to_owned(),
            billing_rule_id: Some(5),
            withdrawal_account_id: Some(1),
            payment_method: PaymentMethod::AutoDebit,
            due_date: "2026-12-27".to_owned(),
            effective_date: "2026-12-28".to_owned(),
            amount_yen: 45_000,
            status: BillStatus::Scheduled,
            source: "mail".to_owned(),
            external_key: None,
            evidence_url: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let csv = "日付,金額,内容,金融機関,口座,カテゴリ\n\
                   2026-12-28,-45000,口座振替 サンプルカード,サンプル銀行,メイン銀行,未分類\n";
        let rows = parse_moneytree(csv.as_bytes(), Some("mt.csv")).unwrap();
        let keys = HashSet::new();
        let ctx = ReconcileContext {
            accounts: &[bank, card],
            billing_rules: &[rule],
            bills: &[bill],
            existing_transactions: &[],
            existing_external_keys: &keys,
            category_rules: &[],
            account_mappings: &[],
        };
        let plan = plan_import(ImportProvider::Moneytree, false, &rows, &ctx);
        assert_eq!(plan.report.settled_bills, 1, "bill marked for settlement");
        assert!(
            plan.actions
                .iter()
                .any(|a| matches!(a, ImportAction::SettleBill { bill_id: 99 })),
            "SettleBill action emitted for bill #99"
        );
        let transfer = plan
            .actions
            .iter()
            .find_map(|a| match a {
                ImportAction::Insert(ins) => Some(ins),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            transfer.kind,
            TransactionKind::Transfer,
            "recorded as transfer"
        );
        assert_eq!(
            transfer.transfer_peer_account_id,
            Some(2),
            "linked to card account"
        );
        assert_eq!(
            plan.report.account_balances[0].computed_balance_yen, 155_000,
            "bank balance reduced from 200k to 155k"
        );
    }

    #[test]
    fn parses_moneyforward_10_col_csv_and_respects_calc_and_transfer_flags() {
        let csv = "計算対象,日付,内容,金額（円）,保有金融機関,大項目,中項目,メモ,振替,ID\n\
                   1,2026/12/05,サンプルスーパー,-2500,メイン銀行,食費,食料品,特売,0,MF001\n\
                   0,2026/12/06,集計除外メモ,-1000,メイン銀行,その他,未分類,,0,MF002\n\
                   1,2026/12/07,口座振替,-50000,メイン銀行,未分類,未分類,,1,MF003\n";
        let (cp932, _, err) = encoding_rs::SHIFT_JIS.encode(csv);
        assert!(!err, "cp932 encode ok");

        let rows = parse_moneyforward(&cp932).unwrap();
        assert_eq!(rows.len(), 3, "3 MF rows parsed");
        assert_eq!(
            rows[0].explicit_external_key.as_deref(),
            Some("moneyforward:MF001"),
            "MF external key"
        );
        assert_eq!(rows[0].category, "食費/食料品", "major/minor joined");
        assert!(!rows[1].calc_target, "calc_target=0 reflected");
        assert!(rows[2].is_transfer, "transfer=1 reflected");
    }
}
