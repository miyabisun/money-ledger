//! Domain types, validation, quantity math, and auto-categorization rules.

use rmcp::schemars;
use serde::{Deserialize, Serialize};

use crate::calendar::{Date, validate_hhmm};

pub const QUANTITY_SCALE: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Bank,
    CreditCard,
    Securities,
    Cash,
    EMoney,
}

impl AccountKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bank => "bank",
            Self::CreditCard => "credit_card",
            Self::Securities => "securities",
            Self::Cash => "cash",
            Self::EMoney => "e_money",
        }
    }

    /// Parses canonical account kind string.
    ///
    /// # Errors
    /// Returns an error if the string does not match a known kind.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "bank" => Ok(Self::Bank),
            "credit_card" => Ok(Self::CreditCard),
            "securities" => Ok(Self::Securities),
            "cash" => Ok(Self::Cash),
            "e_money" => Ok(Self::EMoney),
            other => Err(format!("invalid account kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub kind: AccountKind,
    pub institution: Option<String>,
    pub anchored_balance_yen: i64,
    pub anchored_at: Option<String>,
    pub computed_balance_yen: i64,
    pub funding_cutoff_days_before: i32,
    pub funding_cutoff_time: String,
    pub retry_cutoff_time: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAccount {
    pub name: String,
    pub kind: AccountKind,
    #[serde(default)]
    pub institution: Option<String>,
    #[serde(default)]
    pub anchored_balance_yen: i64,
    #[serde(default)]
    pub anchored_at: Option<String>,
    #[serde(default)]
    pub funding_cutoff_days_before: i32,
    #[serde(default = "default_cutoff_time")]
    pub funding_cutoff_time: String,
    #[serde(default)]
    pub retry_cutoff_time: Option<String>,
}

fn default_cutoff_time() -> String {
    "23:59".to_owned()
}

impl NewAccount {
    /// Validates account creation fields.
    ///
    /// # Errors
    /// Returns an error message on invalid name, cutoff days, or times.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("name must not be empty".to_owned());
        }
        if !(0..=14).contains(&self.funding_cutoff_days_before) {
            return Err("funding_cutoff_days_before must be 0..=14".to_owned());
        }
        validate_hhmm(&self.funding_cutoff_time)?;
        if let Some(ref retry) = self.retry_cutoff_time {
            validate_hhmm(retry)?;
        }
        if let Some(ref anchored) = self.anchored_at {
            Date::parse_prefix(anchored)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchAccount {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: Option<AccountKind>,
    #[serde(default)]
    pub institution: Option<Option<String>>,
    #[serde(default)]
    pub anchored_balance_yen: Option<i64>,
    #[serde(default)]
    pub anchored_at: Option<Option<String>>,
    #[serde(default)]
    pub funding_cutoff_days_before: Option<i32>,
    #[serde(default)]
    pub funding_cutoff_time: Option<String>,
    #[serde(default)]
    pub retry_cutoff_time: Option<Option<String>>,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BalanceAnchorUpdate {
    pub anchored_balance_yen: i64,
    #[serde(default)]
    pub anchored_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingRule {
    pub id: i64,
    pub name: String,
    pub card_account_id: Option<i64>,
    pub withdrawal_account_id: i64,
    pub closing_day: u8,
    pub withdrawal_day: u8,
    pub shift_to_next_business_day: bool,
    pub default_category: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewBillingRule {
    pub name: String,
    #[serde(default)]
    pub card_account_id: Option<i64>,
    pub withdrawal_account_id: i64,
    pub closing_day: u8,
    pub withdrawal_day: u8,
    #[serde(default = "default_true")]
    pub shift_to_next_business_day: bool,
    #[serde(default = "default_category_name")]
    pub default_category: String,
}

fn default_true() -> bool {
    true
}

fn default_category_name() -> String {
    "未分類".to_owned()
}

impl NewBillingRule {
    /// Validates billing rule fields.
    ///
    /// # Errors
    /// Returns an error if name is empty or day is not `1..=28` or `31`.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("name must not be empty".to_owned());
        }
        validate_billing_day("closing_day", self.closing_day)?;
        validate_billing_day("withdrawal_day", self.withdrawal_day)?;
        Ok(())
    }
}

/// Validates that a billing day is `1..=28` or `31` (month-end).
///
/// # Errors
/// Returns an error message when the day is outside the allowed set.
pub fn validate_billing_day(field: &str, day: u8) -> Result<(), String> {
    if (1..=28).contains(&day) || day == 31 {
        Ok(())
    } else {
        Err(format!("{field} must be 1..=28 or 31 (month end)"))
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchBillingRule {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub card_account_id: Option<Option<i64>>,
    #[serde(default)]
    pub withdrawal_account_id: Option<i64>,
    #[serde(default)]
    pub closing_day: Option<u8>,
    #[serde(default)]
    pub withdrawal_day: Option<u8>,
    #[serde(default)]
    pub shift_to_next_business_day: Option<bool>,
    #[serde(default)]
    pub default_category: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaymentMethod {
    AutoDebit,
    ManualPayment,
}

impl PaymentMethod {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoDebit => "auto_debit",
            Self::ManualPayment => "manual_payment",
        }
    }

    /// Parses payment method string.
    ///
    /// # Errors
    /// Returns an error if unknown.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "auto_debit" => Ok(Self::AutoDebit),
            "manual_payment" => Ok(Self::ManualPayment),
            other => Err(format!("invalid payment_method: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BillStatus {
    Scheduled,
    Paid,
    Cancelled,
}

impl BillStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Paid => "paid",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parses bill status string.
    ///
    /// # Errors
    /// Returns an error if unknown.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "scheduled" => Ok(Self::Scheduled),
            "paid" => Ok(Self::Paid),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(format!("invalid bill status: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bill {
    pub id: i64,
    pub title: String,
    pub issuer: String,
    pub billing_rule_id: Option<i64>,
    pub withdrawal_account_id: Option<i64>,
    pub payment_method: PaymentMethod,
    pub due_date: String,
    pub effective_date: String,
    pub amount_yen: i64,
    pub status: BillStatus,
    pub source: String,
    pub external_key: Option<String>,
    pub evidence_url: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewBill {
    pub title: String,
    #[serde(default)]
    pub issuer: String,
    #[serde(default)]
    pub billing_rule_id: Option<i64>,
    #[serde(default)]
    pub withdrawal_account_id: Option<i64>,
    #[serde(default = "default_payment_method")]
    pub payment_method: PaymentMethod,
    pub due_date: String,
    #[serde(default)]
    pub shift_to_next_business_day: Option<bool>,
    pub amount_yen: i64,
    #[serde(default = "default_bill_status")]
    pub status: BillStatus,
    #[serde(default = "default_manual_source")]
    pub source: String,
    #[serde(default)]
    pub external_key: Option<String>,
    #[serde(default)]
    pub evidence_url: Option<String>,
}

fn default_payment_method() -> PaymentMethod {
    PaymentMethod::AutoDebit
}

fn default_bill_status() -> BillStatus {
    BillStatus::Scheduled
}

fn default_manual_source() -> String {
    "manual".to_owned()
}

impl NewBill {
    /// Validates bill creation/upsert fields.
    ///
    /// # Errors
    /// Returns an error if title is empty, date invalid, amount non-positive, or URL unsafe.
    pub fn validate(&self) -> Result<Date, String> {
        if self.title.trim().is_empty() {
            return Err("title must not be empty".to_owned());
        }
        if self.amount_yen <= 0 {
            return Err("amount_yen must be positive".to_owned());
        }
        let due = Date::parse(&self.due_date)?;
        if let Some(ref url) = self.evidence_url {
            validate_url(url)?;
        }
        if let Some(ref key) = self.external_key
            && key.trim().is_empty()
        {
            return Err("external_key must not be blank".to_owned());
        }
        Ok(due)
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchBill {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub issuer: Option<String>,
    #[serde(default)]
    pub billing_rule_id: Option<Option<i64>>,
    #[serde(default)]
    pub withdrawal_account_id: Option<Option<i64>>,
    #[serde(default)]
    pub payment_method: Option<PaymentMethod>,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub amount_yen: Option<i64>,
    #[serde(default)]
    pub status: Option<BillStatus>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub evidence_url: Option<Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransactionKind {
    Expense,
    Income,
    Transfer,
}

impl TransactionKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Expense => "expense",
            Self::Income => "income",
            Self::Transfer => "transfer",
        }
    }

    /// Parses transaction kind string.
    ///
    /// # Errors
    /// Returns an error if unknown.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "expense" => Ok(Self::Expense),
            "income" => Ok(Self::Income),
            "transfer" => Ok(Self::Transfer),
            other => Err(format!("invalid transaction kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransactionStatus {
    Tentative,
    Confirmed,
    NeedsReview,
}

impl TransactionStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tentative => "tentative",
            Self::Confirmed => "confirmed",
            Self::NeedsReview => "needs_review",
        }
    }

    /// Parses transaction status string.
    ///
    /// # Errors
    /// Returns an error if unknown.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "tentative" => Ok(Self::Tentative),
            "confirmed" => Ok(Self::Confirmed),
            "needs_review" => Ok(Self::NeedsReview),
            other => Err(format!("invalid transaction status: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transaction {
    pub id: i64,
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
    pub external_key: Option<String>,
    pub evidence_url: Option<String>,
    #[serde(default)]
    pub exclude_from_pl: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportProvider {
    Moneytree,
    Moneyforward,
}

impl ImportProvider {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Moneytree => "moneytree",
            Self::Moneyforward => "moneyforward",
        }
    }

    /// Parses canonical import provider string.
    ///
    /// # Errors
    /// Returns an error if unknown.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "moneytree" => Ok(Self::Moneytree),
            "moneyforward" => Ok(Self::Moneyforward),
            other => Err(format!("invalid import provider: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountMapping {
    pub id: i64,
    pub provider: ImportProvider,
    pub external_account_key: String,
    pub account_id: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAccountMapping {
    #[serde(default = "default_import_provider")]
    pub provider: ImportProvider,
    pub external_account_key: String,
    pub account_id: i64,
}

fn default_import_provider() -> ImportProvider {
    ImportProvider::Moneytree
}

impl NewAccountMapping {
    /// Validates account mapping fields.
    ///
    /// # Errors
    /// Returns an error if `external_account_key` is blank.
    pub fn validate(&self) -> Result<(), String> {
        if self.external_account_key.trim().is_empty() {
            return Err("external_account_key must not be empty".to_owned());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewCandidate {
    pub candidate_transaction_id: i64,
    pub reason: String,
    pub amount_diff_yen: i64,
    pub date_diff_days: i64,
    pub candidate: Transaction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewItem {
    pub transaction: Transaction,
    pub candidates: Vec<ReviewCandidate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResolveReviewAction {
    Merge,
    ConfirmSeparate,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveReviewRequest {
    pub action: ResolveReviewAction,
    #[serde(default)]
    pub target_transaction_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewTransaction {
    pub account_id: i64,
    pub occurred_on: String,
    pub kind: TransactionKind,
    #[serde(default)]
    pub transfer_peer_account_id: Option<i64>,
    pub amount_yen: i64,
    #[serde(default = "default_tx_status")]
    pub status: TransactionStatus,
    #[serde(default)]
    pub merchant: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub memo: Option<String>,
    #[serde(default = "default_manual_source")]
    pub source: String,
    #[serde(default)]
    pub external_key: Option<String>,
    #[serde(default)]
    pub evidence_url: Option<String>,
}

fn default_tx_status() -> TransactionStatus {
    TransactionStatus::Confirmed
}

impl NewTransaction {
    /// Validates transaction fields.
    ///
    /// # Errors
    /// Returns an error message on invalid date, non-positive amount, invalid transfer peer, or unsafe URL.
    pub fn validate(&self) -> Result<(), String> {
        Date::parse(&self.occurred_on)?;
        if self.amount_yen <= 0 {
            return Err("amount_yen must be positive".to_owned());
        }
        match self.kind {
            TransactionKind::Transfer => match self.transfer_peer_account_id {
                None => {
                    return Err("transfer_peer_account_id is required for transfer".to_owned());
                }
                Some(peer) if peer == self.account_id => {
                    return Err("transfer_peer_account_id must differ from account_id".to_owned());
                }
                Some(_) => {}
            },
            TransactionKind::Expense | TransactionKind::Income => {
                if self.transfer_peer_account_id.is_some() {
                    return Err("transfer_peer_account_id is only allowed for transfer".to_owned());
                }
            }
        }
        if let Some(ref url) = self.evidence_url {
            validate_url(url)?;
        }
        if let Some(ref key) = self.external_key
            && key.trim().is_empty()
        {
            return Err("external_key must not be blank".to_owned());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchTransaction {
    #[serde(default)]
    pub account_id: Option<i64>,
    #[serde(default)]
    pub occurred_on: Option<String>,
    #[serde(default)]
    pub kind: Option<TransactionKind>,
    #[serde(default)]
    pub transfer_peer_account_id: Option<Option<i64>>,
    #[serde(default)]
    pub amount_yen: Option<i64>,
    #[serde(default)]
    pub status: Option<TransactionStatus>,
    #[serde(default)]
    pub merchant: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub memo: Option<Option<String>>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub evidence_url: Option<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryRule {
    pub id: i64,
    pub pattern: String,
    pub category: String,
    pub priority: i32,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewCategoryRule {
    pub pattern: String,
    pub category: String,
    #[serde(default)]
    pub priority: i32,
}

impl NewCategoryRule {
    /// Validates category rule fields.
    ///
    /// # Errors
    /// Returns an error if pattern or category is empty.
    pub fn validate(&self) -> Result<(), String> {
        if self.pattern.trim().is_empty() {
            return Err("pattern must not be empty".to_owned());
        }
        if self.category.trim().is_empty() {
            return Err("category must not be empty".to_owned());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    JpStock,
    ForeignStock,
    MutualFund,
}

impl AssetKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::JpStock => "jp_stock",
            Self::ForeignStock => "foreign_stock",
            Self::MutualFund => "mutual_fund",
        }
    }

    /// Parses asset kind string.
    ///
    /// # Errors
    /// Returns an error if unknown.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "jp_stock" => Ok(Self::JpStock),
            "foreign_stock" => Ok(Self::ForeignStock),
            "mutual_fund" => Ok(Self::MutualFund),
            other => Err(format!("invalid asset_kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Holding {
    pub id: i64,
    pub account_id: i64,
    pub asset_kind: AssetKind,
    pub symbol: String,
    pub name: String,
    pub quantity: String,
    pub quantity_micros: i64,
    pub currency: String,
    pub unit_price: Option<f64>,
    pub fx_rate_jpy: Option<f64>,
    pub market_value_yen: i64,
    pub price_as_of: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewHolding {
    pub account_id: i64,
    pub asset_kind: AssetKind,
    pub symbol: String,
    pub name: String,
    /// Decimal string (up to 6 decimal places), e.g. `"100"` or `"12.3456"`.
    pub quantity: String,
    #[serde(default = "default_currency")]
    pub currency: String,
}

fn default_currency() -> String {
    "JPY".to_owned()
}

impl NewHolding {
    /// Validates holding fields and returns parsed `quantity_micros`.
    ///
    /// # Errors
    /// Returns an error on empty symbol/name, invalid currency, or invalid quantity.
    pub fn validate(&self) -> Result<i64, String> {
        if self.symbol.trim().is_empty() {
            return Err("symbol must not be empty".to_owned());
        }
        if self.name.trim().is_empty() {
            return Err("name must not be empty".to_owned());
        }
        validate_currency(&self.currency)?;
        parse_quantity_micros(&self.quantity)
    }
}

#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchHolding {
    #[serde(default)]
    pub asset_kind: Option<AssetKind>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub quantity: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TradeSide {
    Buy,
    Sell,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HoldingTrade {
    pub account_id: i64,
    pub asset_kind: AssetKind,
    pub symbol: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "default_currency")]
    pub currency: String,
    pub side: TradeSide,
    pub quantity: String,
    pub traded_on: String,
    pub external_key: String,
}

impl HoldingTrade {
    /// Validates trade fields and returns positive `quantity_micros`.
    ///
    /// # Errors
    /// Returns an error if fields are invalid or quantity <= 0.
    pub fn validate(&self) -> Result<i64, String> {
        if self.symbol.trim().is_empty() {
            return Err("symbol must not be empty".to_owned());
        }
        if self.external_key.trim().is_empty() {
            return Err("external_key must not be empty".to_owned());
        }
        Date::parse(&self.traded_on)?;
        validate_currency(&self.currency)?;
        let micros = parse_quantity_micros(&self.quantity)?;
        if micros <= 0 {
            return Err("trade quantity must be positive".to_owned());
        }
        Ok(micros)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketPrice {
    pub symbol: String,
    pub price: f64,
    pub currency: String,
    pub fx_rate_jpy: f64,
    pub as_of: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpsertMarketPrice {
    pub symbol: String,
    pub price: f64,
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default = "default_fx")]
    pub fx_rate_jpy: f64,
    pub as_of: String,
}

fn default_fx() -> f64 {
    1.0
}

impl UpsertMarketPrice {
    /// Validates market price input.
    ///
    /// # Errors
    /// Returns an error if symbol is empty, price negative/non-finite, fx non-positive, or date invalid.
    pub fn validate(&self) -> Result<(), String> {
        if self.symbol.trim().is_empty() {
            return Err("symbol must not be empty".to_owned());
        }
        if !self.price.is_finite() || self.price < 0.0 {
            return Err("price must be a finite non-negative number".to_owned());
        }
        if !self.fx_rate_jpy.is_finite() || self.fx_rate_jpy <= 0.0 {
            return Err("fx_rate_jpy must be a finite positive number".to_owned());
        }
        validate_currency(&self.currency)?;
        Date::parse_prefix(&self.as_of)?;
        Ok(())
    }
}

/// Validates a 3-letter ASCII currency code.
///
/// # Errors
/// Returns an error if not 3 ASCII letters.
pub fn validate_currency(code: &str) -> Result<(), String> {
    if code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic()) {
        Ok(())
    } else {
        Err(format!("currency must be a 3-letter ISO code: {code}"))
    }
}

/// Validates that an evidence URL uses `http://` or `https://`.
///
/// # Errors
/// Returns an error if scheme is missing or disallowed.
pub fn validate_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Ok(())
    } else {
        Err(format!(
            "evidence_url must start with http:// or https://: {url}"
        ))
    }
}

/// Parses a non-negative decimal string (up to 6 decimal places) into millionths.
///
/// # Errors
/// Returns an error if negative, malformed, or exceeds 6 fractional digits.
pub fn parse_quantity_micros(input: &str) -> Result<i64, String> {
    let s = input.trim();
    if s.is_empty() || s.starts_with('-') {
        return Err(format!("quantity must be a non-negative decimal: {input}"));
    }
    let mut parts = s.split('.');
    let whole_str = parts.next().unwrap_or("");
    let frac_str = parts.next();
    if parts.next().is_some() {
        return Err(format!("invalid decimal quantity: {input}"));
    }
    if whole_str.is_empty() || !whole_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid integer part in quantity: {input}"));
    }
    let whole: i64 = whole_str
        .parse()
        .map_err(|_| format!("quantity overflow: {input}"))?;
    let frac: i64 = if let Some(frac_raw) = frac_str {
        if frac_raw.is_empty()
            || frac_raw.len() > 6
            || !frac_raw.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!(
                "quantity fractional part must be 1..=6 digits: {input}"
            ));
        }
        let mut padded = frac_raw.to_owned();
        while padded.len() < 6 {
            padded.push('0');
        }
        padded
            .parse()
            .map_err(|_| format!("invalid fractional part in quantity: {input}"))?
    } else {
        0
    };
    whole
        .checked_mul(QUANTITY_SCALE)
        .and_then(|v| v.checked_add(frac))
        .ok_or_else(|| format!("quantity overflow: {input}"))
}

/// Formats millionths back to a canonical decimal string without trailing zeros.
#[must_use]
pub fn format_quantity_micros(micros: i64) -> String {
    let sign = if micros < 0 { "-" } else { "" };
    let abs = micros.unsigned_abs();
    let scale = QUANTITY_SCALE.unsigned_abs();
    let whole = abs / scale;
    let frac = abs % scale;
    if frac == 0 {
        format!("{sign}{whole}")
    } else {
        let mut frac_str = format!("{frac:06}");
        while frac_str.ends_with('0') {
            frac_str.pop();
        }
        format!("{sign}{whole}.{frac_str}")
    }
}

/// Evaluates market value in integer yen from `quantity_micros`, unit price, and FX rate.
#[must_use]
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
pub fn evaluate_holding_yen(quantity_micros: i64, unit_price: f64, fx_rate_jpy: f64) -> i64 {
    let qty = (quantity_micros as f64) / (QUANTITY_SCALE as f64);
    (qty * unit_price * fx_rate_jpy).round() as i64
}

/// Matches the highest-priority category rule whose pattern appears in `merchant` or `memo`.
#[must_use]
pub fn match_category(
    merchant: &str,
    memo: Option<&str>,
    rules: &[CategoryRule],
) -> Option<String> {
    let merchant_lower = merchant.to_lowercase();
    let memo_lower = memo.unwrap_or("").to_lowercase();
    let mut best: Option<&CategoryRule> = None;
    for rule in rules {
        let pat = rule.pattern.to_lowercase();
        if pat.is_empty() {
            continue;
        }
        if merchant_lower.contains(&pat) || memo_lower.contains(&pat) {
            let replace = match best {
                None => true,
                Some(prev) => {
                    rule.priority > prev.priority
                        || (rule.priority == prev.priority && rule.id < prev.id)
                }
            };
            if replace {
                best = Some(rule);
            }
        }
    }
    best.map(|r| r.category.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantity_micros_parse_and_format() {
        assert_eq!(
            parse_quantity_micros("100").unwrap(),
            100_000_000,
            "integer shares"
        );
        assert_eq!(
            parse_quantity_micros("12.3456").unwrap(),
            12_345_600,
            "fractional mutual fund units"
        );
        assert_eq!(format_quantity_micros(100_000_000), "100", "integer format");
        assert_eq!(
            format_quantity_micros(12_345_600),
            "12.3456",
            "trimmed decimal format"
        );
        assert!(parse_quantity_micros("-1").is_err(), "negative rejected");
        assert!(
            parse_quantity_micros("1.1234567").is_err(),
            "more than 6 decimals rejected"
        );
    }

    #[test]
    fn evaluate_holding_yen_handles_fx_and_fractions() {
        // 10.5 shares * $250.00 * 150 JPY/USD = 393,750 JPY
        let micros = parse_quantity_micros("10.5").unwrap();
        assert_eq!(
            evaluate_holding_yen(micros, 250.0, 150.0),
            393_750,
            "USD stock valuation in JPY"
        );
    }

    #[test]
    fn category_rule_matches_case_insensitively_by_priority() {
        let rules = vec![
            CategoryRule {
                id: 1,
                pattern: "super".to_owned(),
                category: "日用品".to_owned(),
                priority: 1,
                created_at: "2026-12-01T00:00:00Z".to_owned(),
            },
            CategoryRule {
                id: 2,
                pattern: "SUPER MARKET".to_owned(),
                category: "食費".to_owned(),
                priority: 10,
                created_at: "2026-12-01T00:00:00Z".to_owned(),
            },
        ];
        assert_eq!(
            match_category("Example Super Market", None, &rules).as_deref(),
            Some("食費"),
            "higher priority rule wins"
        );
        assert_eq!(
            match_category("Other Shop", Some("bought at super"), &rules).as_deref(),
            Some("日用品"),
            "matches memo when merchant does not match"
        );
    }

    #[test]
    fn validation_rejects_bad_inputs() {
        let tx = NewTransaction {
            account_id: 1,
            occurred_on: "2026-12-07".to_owned(),
            kind: TransactionKind::Transfer,
            transfer_peer_account_id: Some(1),
            amount_yen: 1000,
            status: TransactionStatus::Confirmed,
            merchant: "self".to_owned(),
            category: String::new(),
            memo: None,
            source: "manual".to_owned(),
            external_key: None,
            evidence_url: None,
        };
        assert!(tx.validate().is_err(), "self-transfer rejected");

        let bad_url = validate_url("javascript:alert(1)");
        assert!(bad_url.is_err(), "javascript URL rejected");
        assert!(
            validate_url("https://shoebox.example/doc/1").is_ok(),
            "https URL accepted"
        );
    }
}
