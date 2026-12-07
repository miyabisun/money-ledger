//! Streamable HTTP MCP tools over the same `SQLite` store as the HTTP API.

use std::sync::Arc;

use axum::Router;
use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    db::{BillFilter, TransactionFilter},
    domain::{
        BalanceAnchorUpdate, BillStatus, HoldingTrade, NewAccount, NewBill, NewBillingRule,
        NewCategoryRule, NewHolding, NewTransaction, PatchAccount, PatchBill, PatchTransaction,
        TransactionKind, TransactionStatus, UpsertMarketPrice,
    },
    error::Error,
    http::AppState,
};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyArgs {}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdArgs {
    pub id: i64,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MonthArgs {
    /// Month formatted as `YYYY-MM`.
    pub month: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountUpdateArgs {
    pub id: i64,
    pub changes: PatchAccount,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountBalanceArgs {
    pub id: i64,
    pub anchored_balance_yen: i64,
    #[serde(default)]
    pub anchored_at: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BillListArgs {
    #[serde(default)]
    pub status: Option<BillStatus>,
    #[serde(default)]
    pub withdrawal_account_id: Option<i64>,
    #[serde(default)]
    pub query: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BillUpdateArgs {
    pub id: i64,
    pub changes: PatchBill,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransactionListArgs {
    #[serde(default)]
    pub account_id: Option<i64>,
    #[serde(default)]
    pub kind: Option<TransactionKind>,
    #[serde(default)]
    pub status: Option<TransactionStatus>,
    #[serde(default)]
    pub month: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransactionUpdateArgs {
    pub id: i64,
    pub changes: PatchTransaction,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransactionIngestArgs {
    pub transactions: Vec<NewTransaction>,
}

fn answer(result: Result<Value, Error>) -> CallToolResult {
    match result {
        Ok(value) => CallToolResult::structured(value),
        Err(error) => {
            let mut result = CallToolResult::structured(error.body());
            result.is_error = Some(true);
            result
        }
    }
}

fn to_value(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("ledger records serialize to JSON")
}

#[derive(Clone)]
struct MoneyLedgerMcp {
    store: AppState,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl MoneyLedgerMcp {
    fn new(store: AppState) -> Self {
        Self {
            store,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Get cashflow runway, bank-by-bank withdrawal events, shortfalls, funding deadlines, and free cash."
    )]
    fn ledger_runway(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        answer(self.store.runway().map(to_value))
    }

    #[tool(description = "Get monthly profit & loss summary (excluding transfers) for YYYY-MM.")]
    fn ledger_summary_pl(&self, Parameters(a): Parameters<MonthArgs>) -> CallToolResult {
        answer(self.store.summary_pl(&a.month).map(to_value))
    }

    #[tool(
        description = "Get balance sheet net worth summary (deposits + securities market value - unpaid debt)."
    )]
    fn ledger_summary_bs(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        answer(self.store.summary_bs().map(to_value))
    }

    #[tool(description = "List all accounts with their computed current balances.")]
    fn account_list(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        answer(
            self.store
                .list_accounts()
                .map(|items| json!({"accounts": items})),
        )
    }

    #[tool(description = "Create a new bank, credit_card, securities, cash, or e_money account.")]
    fn account_create(&self, Parameters(a): Parameters<NewAccount>) -> CallToolResult {
        answer(self.store.create_account(&a).map(to_value))
    }

    #[tool(description = "Update account attributes by id.")]
    fn account_update(&self, Parameters(a): Parameters<AccountUpdateArgs>) -> CallToolResult {
        answer(self.store.update_account(a.id, &a.changes).map(to_value))
    }

    #[tool(description = "Update an account's anchor balance and reconciliation timestamp.")]
    fn account_set_balance(&self, Parameters(a): Parameters<AccountBalanceArgs>) -> CallToolResult {
        answer(
            self.store
                .update_account_balance(
                    a.id,
                    &BalanceAnchorUpdate {
                        anchored_balance_yen: a.anchored_balance_yen,
                        anchored_at: a.anchored_at,
                    },
                )
                .map(to_value),
        )
    }

    #[tool(description = "Delete an account by id.")]
    fn account_delete(&self, Parameters(a): Parameters<IdArgs>) -> CallToolResult {
        answer(
            self.store
                .delete_account(a.id)
                .map(|()| json!({"ok": true, "id": a.id, "deleted": true})),
        )
    }

    #[tool(description = "List billing rules for credit cards and recurring auto-debits.")]
    fn billing_rule_list(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        answer(
            self.store
                .list_billing_rules()
                .map(|items| json!({"billing_rules": items})),
        )
    }

    #[tool(description = "Create a billing rule.")]
    fn billing_rule_create(&self, Parameters(a): Parameters<NewBillingRule>) -> CallToolResult {
        answer(self.store.create_billing_rule(&a).map(to_value))
    }

    #[tool(description = "Delete a billing rule by id.")]
    fn billing_rule_delete(&self, Parameters(a): Parameters<IdArgs>) -> CallToolResult {
        answer(
            self.store
                .delete_billing_rule(a.id)
                .map(|()| json!({"ok": true, "id": a.id, "deleted": true})),
        )
    }

    #[tool(description = "List bills (scheduled/paid/cancelled).")]
    fn bill_list(&self, Parameters(a): Parameters<BillListArgs>) -> CallToolResult {
        let filter = BillFilter {
            status: a.status,
            withdrawal_account_id: a.withdrawal_account_id,
            query: a.query,
        };
        answer(
            self.store
                .list_bills(&filter)
                .map(|items| json!({"bills": items})),
        )
    }

    #[tool(
        description = "Create or idempotently upsert a bill (when external_key is provided). Automatically shifts effective_date to next Japanese bank business day."
    )]
    fn bill_upsert(&self, Parameters(a): Parameters<NewBill>) -> CallToolResult {
        answer(
            self.store
                .upsert_bill(&a)
                .map(|(bill, created)| json!({"created": created, "bill": bill})),
        )
    }

    #[tool(description = "Update a bill by id.")]
    fn bill_update(&self, Parameters(a): Parameters<BillUpdateArgs>) -> CallToolResult {
        answer(self.store.update_bill(a.id, &a.changes).map(to_value))
    }

    #[tool(description = "Delete a bill by id.")]
    fn bill_delete(&self, Parameters(a): Parameters<IdArgs>) -> CallToolResult {
        answer(
            self.store
                .delete_bill(a.id)
                .map(|()| json!({"ok": true, "id": a.id, "deleted": true})),
        )
    }

    #[tool(
        description = "List transactions with optional filters (account_id, kind, status, month, query)."
    )]
    fn transaction_list(&self, Parameters(a): Parameters<TransactionListArgs>) -> CallToolResult {
        let filter = TransactionFilter {
            account_id: a.account_id,
            kind: a.kind,
            status: a.status,
            month: a.month,
            query: a.query,
        };
        answer(
            self.store
                .list_transactions(&filter)
                .map(|items| json!({"transactions": items})),
        )
    }

    #[tool(
        description = "Ingest one or more transactions with auto-categorization and external_key idempotent upsert."
    )]
    fn transaction_ingest(
        &self,
        Parameters(a): Parameters<TransactionIngestArgs>,
    ) -> CallToolResult {
        answer(
            self.store
                .ingest_transactions(&a.transactions)
                .map(to_value),
        )
    }

    #[tool(description = "Update a transaction by id.")]
    fn transaction_update(
        &self,
        Parameters(a): Parameters<TransactionUpdateArgs>,
    ) -> CallToolResult {
        answer(
            self.store
                .update_transaction(a.id, &a.changes)
                .map(to_value),
        )
    }

    #[tool(description = "Delete a transaction by id.")]
    fn transaction_delete(&self, Parameters(a): Parameters<IdArgs>) -> CallToolResult {
        answer(
            self.store
                .delete_transaction(a.id)
                .map(|()| json!({"ok": true, "id": a.id, "deleted": true})),
        )
    }

    #[tool(
        description = "Create an auto-categorization rule matching merchant or memo substrings."
    )]
    fn category_rule_create(&self, Parameters(a): Parameters<NewCategoryRule>) -> CallToolResult {
        answer(self.store.create_category_rule(&a).map(to_value))
    }

    #[tool(description = "List securities holdings with latest market valuation in JPY.")]
    fn holding_list(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        answer(
            self.store
                .list_holdings()
                .map(|items| json!({"holdings": items})),
        )
    }

    #[tool(description = "Create a securities holding directly.")]
    fn holding_create(&self, Parameters(a): Parameters<NewHolding>) -> CallToolResult {
        answer(self.store.create_holding(&a).map(to_value))
    }

    #[tool(
        description = "Apply an idempotent securities trade (buy/sell) identified by external_key."
    )]
    fn holding_trade(&self, Parameters(a): Parameters<HoldingTrade>) -> CallToolResult {
        answer(self.store.apply_holding_trade(&a).map(to_value))
    }

    #[tool(description = "Upsert a public market price and FX rate for a symbol.")]
    fn market_price_upsert(&self, Parameters(a): Parameters<UpsertMarketPrice>) -> CallToolResult {
        answer(self.store.upsert_market_price(&a).map(to_value))
    }
}

#[allow(unknown_lints, clippy::unused_async_trait_impl)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for MoneyLedgerMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION")),
        )
    }
}

pub fn endpoint<S: Clone + Send + Sync + 'static>(store: &AppState) -> Router<S> {
    let mcp = MoneyLedgerMcp::new(Arc::clone(store));
    let service = StreamableHttpService::new(
        move || Ok(mcp.clone()),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default().disable_allowed_hosts(),
    );
    Router::new().nest_service("/mcp", service)
}
