import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import App from "./App.svelte";

function mockApi(overrides: Record<string, unknown> = {}) {
  const defaults: Record<string, unknown> = {
    "/api/runway": {
      total_bank_cash_yen: 90000,
      scheduled_bills_yen: 120000,
      unbilled_card_spend_yen: 0,
      total_unpaid_debt_yen: 120000,
      free_cash_yen: -30000,
      last_reconciled_at: "2026-12-01",
      bank_runways: [
        {
          account_id: 1,
          account_name: "メイン銀行",
          institution: "サンプル銀行",
          current_balance_yen: 90000,
          funding_cutoff_days_before: 1,
          funding_cutoff_time: "23:59",
          retry_cutoff_time: "19:00",
          has_shortfall: true,
          max_shortfall_yen: 30000,
          events: [
            {
              bill_id: 1,
              title: "サンプルカード 12月請求",
              issuer: "サンプルカード",
              due_date: "2026-12-27",
              effective_date: "2026-12-28",
              amount_yen: 120000,
              balance_before_yen: 90000,
              balance_after_yen: -30000,
              shortfall_yen: 30000,
              funding_deadline_at: "2026-12-27T23:59",
              retry_deadline_at: "2026-12-28T19:00",
              shortfall_key: "money-ledger:shortfall:1:2026-12-28",
              evidence_url: "https://shoebox.example/doc/1",
            },
          ],
        },
      ],
      manual_bills: [],
    },
    "/api/accounts": [
      {
        id: 1,
        name: "メイン銀行",
        kind: "bank",
        institution: "サンプル銀行",
        anchored_balance_yen: 90000,
        anchored_at: "2026-12-01",
        computed_balance_yen: 90000,
        funding_cutoff_days_before: 1,
        funding_cutoff_time: "23:59",
        retry_cutoff_time: "19:00",
        created_at: "2026-12-01T00:00:00Z",
        updated_at: "2026-12-01T00:00:00Z",
      },
    ],
    "/api/billing-rules": [],
    "/api/bills": [],
    "/api/transactions": [
      {
        id: 10,
        account_id: 1,
        occurred_on: "2026-12-05",
        kind: "expense",
        transfer_peer_account_id: null,
        amount_yen: 3200,
        status: "confirmed",
        merchant: "サンプルスーパー",
        category: "食費",
        memo: null,
        source: "manual",
        external_key: null,
        evidence_url: null,
        created_at: "2026-12-05T00:00:00Z",
        updated_at: "2026-12-05T00:00:00Z",
      },
    ],
    "/api/category-rules": [],
    "/api/holdings": [],
    "/api/account-mappings": [],
    "/api/reconciliation/reviews": [],
    "/api/summary/pl": {
      month: "2026-12",
      total_income_yen: 250000,
      total_expense_yen: 3200,
      net_yen: 246800,
      expenses_by_category: [{ category: "食費", amount_yen: 3200 }],
      income_by_category: [{ category: "給与", amount_yen: 250000 }],
    },
    "/api/summary/bs": {
      bank_cash_yen: 90000,
      cash_and_emoney_yen: 0,
      securities_value_yen: 0,
      total_assets_yen: 90000,
      total_liabilities_yen: 120000,
      net_worth_yen: -30000,
      assets_by_account: [
        {
          account_id: 1,
          account_name: "メイン銀行",
          kind: "bank",
          value_yen: 90000,
        },
      ],
    },
    ...overrides,
  };

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string | URL) => {
      const url = typeof input === "string" ? input : input.toString();
      const base = url.split("?")[0];
      const payload = defaults[base];
      if (payload === undefined) {
        return new Response(JSON.stringify({ message: "not found" }), {
          status: 404,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(JSON.stringify(payload), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }),
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("App", () => {
  it("renders runway shortfall summary and switches tabs with keyboard", async () => {
    mockApi();
    render(App);

    await waitFor(() => {
      expect(screen.getByText("サンプルカード 12月請求")).toBeTruthy();
    });
    expect(screen.getByText("2026-12-27T23:59")).toBeTruthy();
    expect(screen.getAllByText("不足 ¥30,000").length).toBeGreaterThan(0);

    const runwayTab = screen.getByRole("tab", { name: "資金繰り" });
    await fireEvent.keyDown(runwayTab, { key: "ArrowRight" });
    await waitFor(() => {
      expect(screen.getByText("サンプルスーパー")).toBeTruthy();
    });

    await fireEvent.click(screen.getByRole("tab", { name: "収支・資産" }));
    await waitFor(() => {
      expect(screen.getByText("JSON エクスポート")).toBeTruthy();
    });
  });

  it("shows error state and retry button when API fails", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("fail", { status: 500 })),
    );
    render(App);

    await waitFor(() => {
      expect(screen.getByRole("alert")).toBeTruthy();
    });
    expect(screen.getByRole("button", { name: "再読み込み" })).toBeTruthy();
  });

  it("handles import preview, inline account mapping, commit, and review resolution", async () => {
    const fetchMock = vi.fn(async (input: string | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      const base = url.split("?")[0];
      const method = init?.method ?? "GET";

      if (base === "/api/import/moneytree" && method === "POST") {
        const isDry = url.includes("dry_run=true");
        const mapped = fetchMock.mock.calls.some(
          ([u, i]) =>
            String(u).startsWith("/api/account-mappings") &&
            i?.method === "POST",
        );
        return new Response(
          JSON.stringify({
            provider: "moneytree",
            dry_run: isDry,
            total_rows: 2,
            imported: mapped ? 1 : 0,
            deduplicated: 0,
            reconciled_tentative: mapped ? 1 : 0,
            needs_review: 0,
            settled_bills: 0,
            last_reconciled_at: isDry ? null : "2026-12-07T12:00:00Z",
            unmapped_accounts: mapped
              ? []
              : [
                  {
                    provider: "moneytree",
                    external_account_key: "架空銀行 / 普通",
                    institution: "架空銀行",
                    account_name: "普通",
                    row_count: 2,
                    sample_merchant: "サンプル書店",
                  },
                ],
            account_balances: [
              {
                account_id: 1,
                account_name: "メイン銀行",
                kind: "bank",
                anchored_balance_yen: 90000,
                anchored_at: "2026-12-01",
                computed_balance_yen: 86800,
                delta_yen: -3200,
                reported_balance_yen: null,
                discrepancy_yen: null,
              },
            ],
            preview_rows: [
              {
                row_number: 2,
                occurred_on: "2026-12-05",
                account_name: "メイン銀行",
                description: "サンプル書店",
                signed_amount_yen: -3200,
                category: "書籍",
                outcome: "reconciled_tentative",
                note: "仮仕訳 #10 を確定昇格",
              },
            ],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }

      if (base === "/api/account-mappings" && method === "POST") {
        return new Response(
          JSON.stringify({
            id: 7,
            provider: "moneytree",
            external_account_key: "架空銀行 / 普通",
            account_id: 1,
            created_at: "2026-12-07T00:00:00Z",
            updated_at: "2026-12-07T00:00:00Z",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }

      if (base === "/api/transactions/99/resolve" && method === "POST") {
        return new Response(
          JSON.stringify({
            id: 10,
            account_id: 1,
            occurred_on: "2026-12-06",
            kind: "expense",
            transfer_peer_account_id: null,
            amount_yen: 10300,
            status: "confirmed",
            merchant: "海外オンラインストア",
            category: "買物",
            memo: "外貨仮売上",
            source: "mail",
            external_key: "mail:fx:1",
            evidence_url: null,
            exclude_from_pl: false,
            created_at: "2026-12-06T00:00:00Z",
            updated_at: "2026-12-07T00:00:00Z",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }

      const reviewResolved = fetchMock.mock.calls.some(
        ([u, i]) =>
          String(u).includes("/api/transactions/99/resolve") &&
          i?.method === "POST",
      );

      const defaults: Record<string, unknown> = {
        "/api/runway": {
          total_bank_cash_yen: 90000,
          scheduled_bills_yen: 0,
          unbilled_card_spend_yen: 0,
          total_unpaid_debt_yen: 0,
          free_cash_yen: 90000,
          last_reconciled_at: "2026-12-01",
          bank_runways: [],
          manual_bills: [],
        },
        "/api/accounts": [
          {
            id: 1,
            name: "メイン銀行",
            kind: "bank",
            institution: "サンプル銀行",
            anchored_balance_yen: 90000,
            anchored_at: "2026-12-01",
            computed_balance_yen: 90000,
            funding_cutoff_days_before: 1,
            funding_cutoff_time: "23:59",
            retry_cutoff_time: null,
            created_at: "2026-12-01T00:00:00Z",
            updated_at: "2026-12-01T00:00:00Z",
          },
        ],
        "/api/billing-rules": [],
        "/api/bills": [],
        "/api/transactions": [],
        "/api/category-rules": [],
        "/api/holdings": [],
        "/api/account-mappings": [],
        "/api/reconciliation/reviews": reviewResolved
          ? []
          : [
              {
                transaction: {
                  id: 99,
                  account_id: 1,
                  occurred_on: "2026-12-06",
                  kind: "expense",
                  transfer_peer_account_id: null,
                  amount_yen: 10300,
                  status: "needs_review",
                  merchant: "海外オンラインストア",
                  category: "買物",
                  memo: null,
                  source: "moneytree",
                  external_key: "moneytree:fx:1",
                  evidence_url: null,
                  exclude_from_pl: false,
                  created_at: "2026-12-06T00:00:00Z",
                  updated_at: "2026-12-06T00:00:00Z",
                },
                candidates: [
                  {
                    candidate_transaction_id: 10,
                    reason: "amount_or_date_near_match",
                    amount_diff_yen: 300,
                    date_diff_days: 1,
                    candidate: {
                      id: 10,
                      account_id: 1,
                      occurred_on: "2026-12-05",
                      kind: "expense",
                      transfer_peer_account_id: null,
                      amount_yen: 10000,
                      status: "tentative",
                      merchant: "Visa加盟店",
                      category: "未分類",
                      memo: "外貨仮売上",
                      source: "mail",
                      external_key: "mail:fx:1",
                      evidence_url: null,
                      exclude_from_pl: false,
                      created_at: "2026-12-05T00:00:00Z",
                      updated_at: "2026-12-05T00:00:00Z",
                    },
                  },
                ],
              },
            ],
        "/api/summary/pl": {
          month: "2026-12",
          total_income_yen: 0,
          total_expense_yen: 0,
          net_yen: 0,
          expenses_by_category: [],
          income_by_category: [],
        },
        "/api/summary/bs": {
          bank_cash_yen: 90000,
          cash_and_emoney_yen: 0,
          securities_value_yen: 0,
          total_assets_yen: 90000,
          total_liabilities_yen: 0,
          net_worth_yen: 90000,
          assets_by_account: [],
        },
      };
      return new Response(JSON.stringify(defaults[base] ?? []), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    });
    vi.stubGlobal("fetch", fetchMock);
    render(App);

    await waitFor(() => {
      expect(screen.getByRole("tab", { name: "取込・突合" })).toBeTruthy();
    });
    await fireEvent.click(screen.getByRole("tab", { name: "取込・突合" }));

    // Review item visible & mergeable
    await waitFor(() => {
      expect(screen.getByText(/海外オンラインストア/)).toBeTruthy();
    });
    await fireEvent.click(
      screen.getByRole("button", { name: "この仮仕訳と統合" }),
    );
    await waitFor(() => {
      expect(screen.getByText("要確認の取引はありません。")).toBeTruthy();
    });

    // File select -> preview -> unmapped -> save mapping -> commit
    const fileInput = screen.getByLabelText("明細ファイル") as HTMLInputElement;
    const csvFile = new File(["日付,金額\n2026-12-05,-3200\n"], "mt.csv", {
      type: "text/csv",
    });
    Object.defineProperty(fileInput, "files", { value: [csvFile] });
    await fireEvent.change(fileInput);

    await fireEvent.click(
      screen.getByRole("button", { name: "プレビューを実行" }),
    );
    await waitFor(() => {
      expect(screen.getByText("架空銀行 / 普通")).toBeTruthy();
    });

    await fireEvent.click(
      screen.getByRole("button", { name: "保存して再確認" }),
    );
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: "本取り込みを実行" }),
      ).toBeTruthy();
    });

    await fireEvent.click(
      screen.getByRole("button", { name: "本取り込みを実行" }),
    );
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain("取り込み完了");
    });
  });
});
