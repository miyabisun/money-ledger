import type {
  Account,
  AccountKind,
  AccountMapping,
  AssetKind,
  Bill,
  BillStatus,
  BillingRule,
  BsSummary,
  CategoryRule,
  Holding,
  ImportProvider,
  ImportReport,
  PaymentMethod,
  PlSummary,
  ReviewItem,
  RunwayReport,
  Transaction,
  TransactionKind,
  TransactionStatus,
} from "./types";

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, {
    ...init,
    headers: {
      ...(init?.body ? { "Content-Type": "application/json" } : {}),
      ...init?.headers,
    },
  });
  if (!response.ok) {
    let message = `HTTP ${response.status}`;
    try {
      const data = (await response.json()) as { message?: string };
      if (data.message) {
        message = data.message;
      }
    } catch {
      // keep status fallback
    }
    throw new Error(message);
  }
  if (response.status === 204) {
    return undefined as T;
  }
  return (await response.json()) as T;
}

export const api = {
  getRunway: () => request<RunwayReport>("/api/runway"),
  getAccounts: () => request<Account[]>("/api/accounts"),
  createAccount: (body: {
    name: string;
    kind: AccountKind;
    institution?: string | null;
    anchored_balance_yen: number;
    anchored_at?: string | null;
    funding_cutoff_days_before: number;
    funding_cutoff_time: string;
    retry_cutoff_time?: string | null;
  }) =>
    request<Account>("/api/accounts", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  updateAccountBalance: (
    id: number,
    body: { anchored_balance_yen: number; anchored_at?: string | null },
  ) =>
    request<Account>(`/api/accounts/${id}/balance`, {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteAccount: (id: number) =>
    request<void>(`/api/accounts/${id}`, { method: "DELETE" }),

  getBillingRules: () => request<BillingRule[]>("/api/billing-rules"),
  createBillingRule: (body: {
    name: string;
    card_account_id?: number | null;
    withdrawal_account_id: number;
    closing_day: number;
    withdrawal_day: number;
    shift_to_next_business_day: boolean;
    default_category: string;
  }) =>
    request<BillingRule>("/api/billing-rules", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteBillingRule: (id: number) =>
    request<void>(`/api/billing-rules/${id}`, { method: "DELETE" }),

  getBills: (params?: { status?: string; q?: string }) => {
    const sp = new URLSearchParams();
    if (params?.status) sp.set("status", params.status);
    if (params?.q) sp.set("q", params.q);
    const qs = sp.toString();
    return request<Bill[]>(`/api/bills${qs ? `?${qs}` : ""}`);
  },
  upsertBill: (body: {
    title: string;
    issuer: string;
    billing_rule_id?: number | null;
    withdrawal_account_id?: number | null;
    payment_method: PaymentMethod;
    due_date: string;
    amount_yen: number;
    status?: BillStatus;
    source?: string;
    external_key?: string | null;
    evidence_url?: string | null;
  }) =>
    request<Bill>("/api/bills", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  updateBill: (
    id: number,
    body: { status?: BillStatus; amount_yen?: number },
  ) =>
    request<Bill>(`/api/bills/${id}`, {
      method: "PATCH",
      body: JSON.stringify(body),
    }),
  deleteBill: (id: number) =>
    request<void>(`/api/bills/${id}`, { method: "DELETE" }),

  getTransactions: (params?: {
    kind?: string;
    status?: string;
    q?: string;
  }) => {
    const sp = new URLSearchParams();
    if (params?.kind) sp.set("kind", params.kind);
    if (params?.status) sp.set("status", params.status);
    if (params?.q) sp.set("q", params.q);
    const qs = sp.toString();
    return request<Transaction[]>(`/api/transactions${qs ? `?${qs}` : ""}`);
  },
  upsertTransaction: (body: {
    account_id: number;
    occurred_on: string;
    kind: TransactionKind;
    transfer_peer_account_id?: number | null;
    amount_yen: number;
    status: TransactionStatus;
    merchant: string;
    category: string;
    memo?: string | null;
    source?: string;
    evidence_url?: string | null;
  }) =>
    request<Transaction>("/api/transactions", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  updateTransaction: (
    id: number,
    body: { status?: TransactionStatus; category?: string; merchant?: string },
  ) =>
    request<Transaction>(`/api/transactions/${id}`, {
      method: "PATCH",
      body: JSON.stringify(body),
    }),
  deleteTransaction: (id: number) =>
    request<void>(`/api/transactions/${id}`, { method: "DELETE" }),

  getCategoryRules: () => request<CategoryRule[]>("/api/category-rules"),
  createCategoryRule: (body: {
    pattern: string;
    category: string;
    priority: number;
  }) =>
    request<CategoryRule>("/api/category-rules", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteCategoryRule: (id: number) =>
    request<void>(`/api/category-rules/${id}`, { method: "DELETE" }),

  getHoldings: () => request<Holding[]>("/api/holdings"),
  createHolding: (body: {
    account_id: number;
    asset_kind: AssetKind;
    symbol: string;
    name: string;
    quantity: string;
    currency: string;
  }) =>
    request<Holding>("/api/holdings", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteHolding: (id: number) =>
    request<void>(`/api/holdings/${id}`, { method: "DELETE" }),
  applyHoldingTrade: (body: {
    account_id: number;
    asset_kind: AssetKind;
    symbol: string;
    name?: string | null;
    currency: string;
    side: "buy" | "sell";
    quantity: string;
    traded_on: string;
    external_key: string;
  }) =>
    request<{ applied: boolean; holding: Holding }>("/api/holdings/trade", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  upsertMarketPrice: (body: {
    symbol: string;
    price: number;
    currency: string;
    fx_rate_jpy: number;
    as_of: string;
  }) =>
    request<unknown>("/api/market-prices", {
      method: "POST",
      body: JSON.stringify(body),
    }),

  getPl: (month: string) =>
    request<PlSummary>(`/api/summary/pl?month=${encodeURIComponent(month)}`),
  getBs: () => request<BsSummary>("/api/summary/bs"),

  getAccountMappings: (provider?: ImportProvider) =>
    request<AccountMapping[]>(
      provider
        ? `/api/account-mappings?provider=${encodeURIComponent(provider)}`
        : "/api/account-mappings",
    ),
  upsertAccountMapping: (body: {
    provider: ImportProvider;
    external_account_key: string;
    account_id: number;
  }) =>
    request<AccountMapping>("/api/account-mappings", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteAccountMapping: (id: number) =>
    request<void>(`/api/account-mappings/${id}`, { method: "DELETE" }),

  getReviewItems: () => request<ReviewItem[]>("/api/reconciliation/reviews"),
  resolveReview: (
    id: number,
    body: {
      action: "merge" | "confirm_separate";
      target_transaction_id?: number;
    },
  ) =>
    request<Transaction>(`/api/transactions/${id}/resolve`, {
      method: "POST",
      body: JSON.stringify(body),
    }),

  importStatement: async (
    provider: ImportProvider,
    file: File,
    dryRun: boolean,
  ): Promise<ImportReport> => {
    const form = new FormData();
    form.append("file", file, file.name);
    form.append("dry_run", dryRun ? "true" : "false");
    const response = await fetch(
      `/api/import/${provider}?dry_run=${dryRun ? "true" : "false"}`,
      {
        method: "POST",
        body: form,
      },
    );
    if (!response.ok) {
      let message = `HTTP ${response.status}`;
      try {
        const data = (await response.json()) as { message?: string };
        if (data.message) {
          message = data.message;
        }
      } catch {
        // keep status fallback
      }
      throw new Error(message);
    }
    return (await response.json()) as ImportReport;
  },
};
