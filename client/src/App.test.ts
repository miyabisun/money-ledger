import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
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
});
