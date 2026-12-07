export type AccountKind =
  "bank" | "credit_card" | "securities" | "cash" | "e_money";

export type PaymentMethod = "auto_debit" | "manual_payment";
export type BillStatus = "scheduled" | "paid" | "cancelled";
export type TransactionKind = "expense" | "income" | "transfer";
export type TransactionStatus = "tentative" | "confirmed" | "needs_review";
export type AssetKind = "jp_stock" | "foreign_stock" | "mutual_fund";

export interface Account {
  id: number;
  name: string;
  kind: AccountKind;
  institution: string | null;
  anchored_balance_yen: number;
  anchored_at: string | null;
  computed_balance_yen: number;
  funding_cutoff_days_before: number;
  funding_cutoff_time: string;
  retry_cutoff_time: string | null;
  created_at: string;
  updated_at: string;
}

export interface BillingRule {
  id: number;
  name: string;
  card_account_id: number | null;
  withdrawal_account_id: number;
  closing_day: number;
  withdrawal_day: number;
  shift_to_next_business_day: boolean;
  default_category: string;
  created_at: string;
  updated_at: string;
}

export interface Bill {
  id: number;
  title: string;
  issuer: string;
  billing_rule_id: number | null;
  withdrawal_account_id: number | null;
  payment_method: PaymentMethod;
  due_date: string;
  effective_date: string;
  amount_yen: number;
  status: BillStatus;
  source: string;
  external_key: string | null;
  evidence_url: string | null;
  created_at: string;
  updated_at: string;
}

export interface Transaction {
  id: number;
  account_id: number;
  occurred_on: string;
  kind: TransactionKind;
  transfer_peer_account_id: number | null;
  amount_yen: number;
  status: TransactionStatus;
  merchant: string;
  category: string;
  memo: string | null;
  source: string;
  external_key: string | null;
  evidence_url: string | null;
  created_at: string;
  updated_at: string;
}

export interface CategoryRule {
  id: number;
  pattern: string;
  category: string;
  priority: number;
  created_at: string;
}

export interface Holding {
  id: number;
  account_id: number;
  asset_kind: AssetKind;
  symbol: string;
  name: string;
  quantity: string;
  quantity_micros: number;
  currency: string;
  unit_price: number | null;
  fx_rate_jpy: number | null;
  market_value_yen: number;
  price_as_of: string | null;
  created_at: string;
  updated_at: string;
}

export interface RunwayEvent {
  bill_id: number;
  title: string;
  issuer: string;
  due_date: string;
  effective_date: string;
  amount_yen: number;
  balance_before_yen: number;
  balance_after_yen: number;
  shortfall_yen: number;
  funding_deadline_at: string;
  retry_deadline_at: string | null;
  shortfall_key: string;
  evidence_url: string | null;
}

export interface BankRunway {
  account_id: number;
  account_name: string;
  institution: string | null;
  current_balance_yen: number;
  funding_cutoff_days_before: number;
  funding_cutoff_time: string;
  retry_cutoff_time: string | null;
  has_shortfall: boolean;
  max_shortfall_yen: number;
  events: RunwayEvent[];
}

export interface ManualBillEvent {
  bill_id: number;
  title: string;
  issuer: string;
  due_date: string;
  effective_date: string;
  amount_yen: number;
  evidence_url: string | null;
}

export interface RunwayReport {
  total_bank_cash_yen: number;
  scheduled_bills_yen: number;
  unbilled_card_spend_yen: number;
  total_unpaid_debt_yen: number;
  free_cash_yen: number;
  last_reconciled_at: string | null;
  bank_runways: BankRunway[];
  manual_bills: ManualBillEvent[];
}

export interface CategoryTotal {
  category: string;
  amount_yen: number;
}

export interface PlSummary {
  month: string;
  total_income_yen: number;
  total_expense_yen: number;
  net_yen: number;
  expenses_by_category: CategoryTotal[];
  income_by_category: CategoryTotal[];
}

export interface AccountAssetRow {
  account_id: number;
  account_name: string;
  kind: AccountKind;
  value_yen: number;
}

export interface BsSummary {
  bank_cash_yen: number;
  cash_and_emoney_yen: number;
  securities_value_yen: number;
  total_assets_yen: number;
  total_liabilities_yen: number;
  net_worth_yen: number;
  assets_by_account: AccountAssetRow[];
}
